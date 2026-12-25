//! Handoffs: one agent passing work to another through Mirador.
//!
//! `mira agent send <name> "…"` types a message into another agent's
//! terminal, as its next prompt; `mira agent wait <name>` blocks until that
//! agent has worked and stopped. A message is typed, so the rules here are
//! about what typing can do wrong:
//!
//! - into a plain shell it would run as a command: only a pane running an
//!   agent receives one;
//! - into a pane whose agent was started but is not running yet it would
//!   reach the shell first: the message waits for the agent, and is
//!   refused if it never comes up;
//! - into a permission prompt it would answer it: an agent waiting on a
//!   person is refused (unless forced);
//! - a newline would submit half of it: the message goes in as one
//!   bracketed paste, then Enter — and every escape and control character
//!   but newline and tab is taken out first, so it cannot end the paste
//!   early and type the rest as keystrokes.
//!
//! `mira agent clear` types an agent's own new-conversation command under
//! the first two rules; a working agent takes it once its turn is over.
//!
//! A name is looked up in the sender's tab — its teammates — by team
//! member name, then session name, then role. `<team>/<name>` looks it up
//! the same way in the tab running that team instead. A pane id reaches
//! any pane.

use cmux_protocol::AgentStatus;

/// An agent a name may refer to: a pane of the sender's tab.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Candidate {
    pub pane: String,
    /// Its name in the tab's team, if it is a member.
    pub member: Option<String>,
    /// Its Claude Code session's name.
    pub session: Option<String>,
    pub role: Option<String>,
}

/// The pane `name` refers to among `candidates`: a team member's name
/// first, then a session's, then a role's — the first kind that matches
/// at all, which must match one pane. Two reviewers are `reviewer-1` and
/// `reviewer-2`, never "reviewer".
/// `team` is the running team whose tab the candidates are, when the name
/// came as `<team>/<name>`; none for the sender's own tab. It changes only
/// what a miss says.
pub fn resolve(name: &str, candidates: &[Candidate], team: Option<&str>) -> Result<String, String> {
    let name = name.trim();
    let kinds: [fn(&Candidate) -> Option<&String>; 3] = [|c| c.member.as_ref(), |c| c.session.as_ref(), |c| c.role.as_ref()];
    for kind in kinds {
        let hits: Vec<&Candidate> = candidates.iter().filter(|c| kind(c).is_some_and(|n| n == name)).collect();
        match hits.as_slice() {
            [] => continue,
            [one] => return Ok(one.pane.clone()),
            many => {
                let names: Vec<String> = many.iter().map(|c| label(c)).collect();
                return Err(format!("`{name}` is more than one agent here: {}", names.join(", ")));
            }
        }
    }
    let known: Vec<String> = candidates.iter().map(label).collect();
    let known = if known.is_empty() { " — there are none".to_string() } else { format!(" (there are: {})", known.join(", ")) };
    Err(match team {
        Some(team) => format!("team `{team}` has no agent `{name}`{known}"),
        None => format!("no agent `{name}` in this tab{known}; `<team>/<name>` reaches another tab's team"),
    })
}

fn label(c: &Candidate) -> String {
    c.member
        .clone()
        .or_else(|| c.session.clone())
        .or_else(|| c.role.clone())
        .unwrap_or_else(|| c.pane.clone())
}

/// What a sender may call itself in a message: the same names, in the same
/// order.
pub fn sender_name(c: &Candidate) -> Option<String> {
    c.member.clone().or_else(|| c.session.clone()).or_else(|| c.role.clone())
}

/// Whether a pane's agent can be typed into yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    /// Started (launched, resumed, restored) but not yet seen running:
    /// its shell would take what is typed. Worth waiting for.
    Starting,
    /// Started longer ago than the app waits for any agent
    /// (`agents::START_GRACE`): it is not coming.
    NeverStarted,
    NotAgent,
}

/// Where a pane's agent is: `is_agent` and `live` (seen running) as the
/// pane says, `started` how long since it was started or resumed while
/// not yet seen. `sees_processes` is false on Windows, which lists no
/// processes, so nothing is ever seen running there: an agent counts as
/// ready, as it always did.
pub fn readiness(
    is_agent: bool,
    live: bool,
    started: Option<std::time::Duration>,
    sees_processes: bool,
) -> Readiness {
    if !is_agent {
        return Readiness::NotAgent;
    }
    match started {
        _ if live || !sees_processes => Readiness::Ready,
        Some(waited) if waited >= crate::agents::START_GRACE => Readiness::NeverStarted,
        Some(_) => Readiness::Starting,
        // Known from a hook, not started from here: nothing to wait for.
        None => Readiness::Ready,
    }
}

/// Whether an agent with `status` may be typed into. One waiting on a
/// person is in a prompt the message would answer.
pub fn can_receive(status: Option<AgentStatus>, force: bool) -> Result<(), String> {
    if status == Some(AgentStatus::NeedsYou) && !force {
        return Err("it is waiting on a person (a permission prompt, a question): \
                    a message would answer it. Try again once it moves on, or --force"
            .into());
    }
    Ok(())
}

/// Whether an agent with `status` may be ended to be started again: one at
/// work would have its turn cut, one waiting on shells in the background
/// would lose them.
pub fn can_end(status: Option<AgentStatus>, force: bool) -> Result<(), String> {
    match status {
        Some(AgentStatus::Working) if !force => {
            Err("it is at work: ending it would cut its turn. Try again once it is idle, or --force".into())
        }
        Some(AgentStatus::Background) if !force => {
            Err("shells it started run in the background, and would end with it. Try again once they are done, or --force".into())
        }
        _ => Ok(()),
    }
}

/// Whether a Codex here reads what is typed into it as keys, one per
/// character: on Windows, whose console input has no bracketed paste
/// (ConPTY drops its markers). A parameter where it is used, so both
/// platforms' bytes are tested everywhere.
pub const CODEX_READS_KEYS: bool = cfg!(windows);

/// The bytes to write to the recipient's terminal: the message, said to be
/// from `from`, as one bracketed paste, then Enter as its own write — a TUI
/// that sees the paste and the Enter in one read can take the Enter as
/// part of the paste. `reads_keys` is [`CODEX_READS_KEYS`].
pub fn keystrokes(
    message: &str,
    from: Option<&str>,
    harness: Option<cmux_protocol::Harness>,
    reads_keys: bool,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    // The header's end. A Codex reading keys gets a newline (LF) as
    // Ctrl+Enter, which its input box keeps only inside a paste burst and
    // drops outside one, so the header could run into the message. There it
    // ends with a space, which is text and nothing else: the header shares
    // the first line, by design. No key stands in for the line break:
    // Alt+Enter (ESC CR) can be split across ConPTY's reads into the Esc key
    // and an Enter that submits, and Codex lets a person bind it to submit.
    let header_end = if reads_keys && harness == Some(cmux_protocol::Harness::Codex) { " " } else { "\n" };
    let body = framed(message, from, header_end)?;
    let mut paste = b"\x1b[200~".to_vec();
    paste.extend_from_slice(body.as_bytes());
    paste.extend_from_slice(b"\x1b[201~");
    Ok((paste, b"\r".to_vec()))
}

/// The message as the recipient reads it, said to be from `from`: what
/// [`keystrokes`] pastes, but for a Codex reading keys, whose header ends
/// with a space, and what [`codex_queue_args`] queues, so a message reads
/// the same whichever way it went.
pub fn message_text(message: &str, from: Option<&str>) -> Result<String, String> {
    framed(message, from, "\n")
}

/// The message cleaned of control characters, under a header naming
/// `from` that ends with `header_end`.
fn framed(message: &str, from: Option<&str>, header_end: &str) -> Result<String, String> {
    let clean: String = message
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect::<String>()
        .replace('\t', "  ");
    let clean = clean.trim();
    if clean.is_empty() {
        return Err("the message is empty".into());
    }
    Ok(match from {
        Some(from) => format!("{HEADER_START}{from}{HEADER_END}{header_end}{clean}"),
        None => clean.to_string(),
    })
}

/// The arguments to `codex` that hand `text` (from [`message_text`]) to
/// the thread of a Codex pane's `agent_session` (`codex:<thread>`), with
/// no typing: `codex queue` runs it at once when Codex is idle, and as a
/// turn of its own after a running one, never as a steer of it. None for
/// a pane with no Codex thread recorded, or a record whose id is not a
/// plain thread id. The message goes as `--message=<text>`, in one
/// argument, so a text that starts with `-` is never read as a flag.
pub fn codex_queue_args(agent_session: Option<&str>, text: &str) -> Option<Vec<String>> {
    let thread = crate::codex_trail::thread_id(agent_session?.strip_prefix("codex:")?)?;
    Some(vec!["queue".into(), "--thread".into(), thread, format!("--message={text}")])
}

/// Reads a finished `codex queue` run from its exit code and its output
/// (stderr and stdout together): Ok when the message was queued, else why
/// not. Every failure is the sender's cue to type the message, as for
/// every other harness; the reason is only logged.
///
/// Codex says `Queued message … for thread …` and exits 0, or `Error: …
/// no rollout found for thread id …` and exits 1: a fresh Codex before
/// its first turn, or one run under another `CODEX_HOME`. A Codex older
/// than `queue` takes the word as its prompt and then refuses `--thread`
/// (clap: `unexpected argument`), or refuses the subcommand itself
/// (`unrecognized subcommand`). A shell's 127 is a `codex` it could not
/// find, on a remote over ssh.
pub fn queue_outcome(exit: Option<i32>, output: &str) -> Result<(), String> {
    if exit == Some(0) {
        return Ok(());
    }
    if output.contains("no rollout found") {
        return Err("Codex has no thread to queue on yet (before its first turn)".into());
    }
    if exit == Some(127) || output.contains("unrecognized subcommand") || output.contains("unexpected argument") {
        return Err("this Codex has no `codex queue`".into());
    }
    let said = output.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or_default();
    let code = exit.map_or("a signal".to_string(), |c| format!("exit {c}"));
    Err(if said.is_empty() { format!("codex queue: {code}") } else { format!("codex queue: {said} ({code})") })
}

/// Runs `program` (a `codex`) with `args` from [`codex_queue_args`] and
/// `env` on top of this process's, and reads how it ended
/// ([`queue_outcome`]). No shell: the message is one argument. Killed at
/// `limit`, which is a failure: whatever `codex` turns out to be, a send
/// never hangs on it. Its output goes to a file, read once it exits, not
/// to a pipe: a process it leaves behind (an npm `codex` is a node
/// wrapper, and Codex can start a daemon) would hold a pipe open, and a
/// read to its end would wait for that process, past `limit`.
pub fn run_codex_queue(
    program: &std::path::Path,
    args: &[String],
    env: &[(&str, String)],
    limit: std::time::Duration,
) -> Result<(), String> {
    use std::process::{Command, Stdio};
    static RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let out = std::env::temp_dir().join(format!("mira-codex-queue-{}-{run}.log", std::process::id()));
    let said = |out: &std::path::Path| {
        let text = std::fs::read(out).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let _ = std::fs::remove_file(out);
        text
    };
    let file = std::fs::File::create(&out).map_err(|e| format!("codex queue: {e}"))?;
    let (stdout, stderr) = match file.try_clone() {
        Ok(copy) => (Stdio::from(file), Stdio::from(copy)),
        Err(e) => {
            said(&out);
            return Err(format!("codex queue: {e}"));
        }
    };
    let spawned = Command::new(program)
        .args(args)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => {
            said(&out);
            return Err(match e.kind() {
                std::io::ErrorKind::NotFound => format!("no {} to run", program.display()),
                _ => format!("codex queue: {e}"),
            });
        }
    };
    let deadline = std::time::Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                said(&out);
                return Err(format!("codex queue did not answer in {limit:?}"));
            }
            Err(e) => {
                said(&out);
                return Err(format!("codex queue: {e}"));
            }
        }
    };
    queue_outcome(status.code(), &said(&out))
}

/// Whether a turn whose prompt is `prompt` (a turn start the rollout
/// told, [`crate::codex_trail::RolloutEvent::Started`]) is the one
/// carrying `sent`, a queued [`message_text`]. The text has to be the one
/// sent, header included: two messages alike but for a word are two
/// messages. Only line endings and trailing whitespace may differ, as
/// Codex may store them.
pub fn turn_carries(prompt: &str, sent: &str) -> bool {
    let norm = |s: &str| s.replace("\r\n", "\n").trim_end().to_string();
    norm(prompt) == norm(sent)
}

/// The line [`keystrokes`] puts above a message, around the sender's
/// name: `[message from <from>, via mira agent send]`. [`received`] finds
/// it again on screen by the same two halves.
const HEADER_START: &str = "[message from ";
const HEADER_END: &str = ", via mira agent send]";

/// What a TUI draws before the text of a prompt in its history: Claude
/// Code's `❯`, Codex's `›`, a plain `>`, OpenCode's `┃`, a box's `│`.
const GUTTER: [char; 5] = ['❯', '›', '>', '┃', '│'];

/// A run of one screen row that is part of a message received through
/// `mira agent send`: chars `start..end` of row `row`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageSpan {
    pub row: usize,
    pub start: usize,
    pub end: usize,
}

/// The messages an agent received with `mira agent send` that `rows`, a
/// screen's lines as text, show: each its header and body, one span a
/// row, from the row's text — never the gutter or prompt glyph before it
/// — to its last non-blank char. Columns count chars.
///
/// A header row is, after a leading part of only whitespace and
/// [`GUTTER`] glyphs, exactly `[message from <name>, via mira agent send]`
/// up to trailing spaces — or that header, one space and text: a Codex
/// that reads keys gets its header ended by a space, not a line break
/// ([`keystrokes`]), so the message's first line shares the header's row
/// and is colored with it. Anything else before it — Claude Code's `⏺`, a
/// shell's `$ mira …`, a quote, words — makes it no header, so an agent
/// that merely mentions or runs `mira agent send` is not colored. A
/// header with whitespace alone before it — Pi draws no glyph — counts
/// only under a blank row, a rule (`─`, `━`) or the screen's top, where
/// Pi puts its messages: an agent's own output quoting the header on a
/// row of its own, under the line that introduces it, is none. A
/// header the TUI wrapped over two rows, as it does in a narrow pane such
/// as the agent wall's tiles, is found too: one row ends with the
/// header's first part, cut at a space, and the next, at the same text
/// column, holds the rest.
///
/// The body is the rows after it whose text starts at the header's text
/// column, with only whitespace and gutter before it, up to the first row
/// blank after its gutter (Claude Code's and Codex's blank line,
/// OpenCode's bare `┃`), starting left of that column (Pi's `──` rule),
/// starting with Claude Code's `⎿` or `⏺`, or drawn over the
/// conversation ([`over_conversation`]), or the screen's end. A message
/// with a blank line of its own, or a row starting with one of those
/// glyphs, is thus colored only up to it — accepted, for a rule that
/// needs nothing but the screen.
///
/// The first row may also be a message on its own row: in its
/// full-screen view Claude Code pins an earlier prompt at the screen's
/// top, cut to one row — `❯ [message from <name>, via mira agent send]
/// <text> …`. With Claude Code's `❯` before it and text after the header,
/// that row is colored by itself, and it is not the header of the rows
/// under it: those belong to a later message, scrolled up into view.
/// Only the first row, and only after `❯`: anywhere else, and under
/// Codex's `›` on the first row too, a header with text after it is the
/// header-and-first-line form above, the header of the rows under it.
///
/// A body whose header has scrolled off the top is found by memory:
/// `seen` holds bodies earlier screens showed under their header, oldest
/// first, each row whole as the screen drew it, gutter and indentation
/// included, trailing spaces off. The longest run of rows at the top —
/// under the pinned row, if any — equal to consecutive rows of one of
/// them is colored as a body, if the run ends where a body would: at
/// the screen's end, or above a row that could not go on a body. A run that
/// stops on a row that could go on but differs is a line quoted inside
/// other text — the person's prompt quoting a body row, scrolled so the
/// quote is on top, or the agent's own indented output — and is none.
/// Only at the top, where a scrolled message is cut: lower on the
/// screen, rows equal to a message's are someone repeating it. And whole
/// rows, so the person's `❯ foo` is never a body's `  foo`. What is left
/// cannot be told from the screen, and is colored: the person retyping a
/// body's last rows as the whole of a prompt, scrolled to the top, with
/// the blank row under it that ends a body too; and, for a body
/// remembered open (below), any text whose top rows equal its last two or
/// more and that goes on body-shaped, no deeper than the body, which is
/// colored and learned.
///
/// A body cut off by the end of what shows ([`cut_off`]) is remembered
/// open, and a message longer than the screen is learned as it scrolls: a
/// run of two rows or more — one equal row is easily a coincidence — that
/// reaches an open body's last remembered row goes on by the body rule,
/// over the rows that follow, and the body is remembered with them, open
/// again if they are cut off too. It takes no row whose text starts deeper
/// than all of the body's remembered rows, which is how a diff right under
/// the message looks, and stops there, still open: the next screen meets
/// the same row after the same rows, and stops there again. The cost: a
/// long message whose later part indents deeper than what was seen of it
/// is white from there until its header shows again. Any other run keeps
/// the test above. The memory returned is `seen` with this screen's bodies
/// added (a longer view of one already seen replaces it), the last
/// [`SEEN_MESSAGES`] kept.
///
/// That memory is of what the screen showed, after the TUI wrapped,
/// indented and truncated it — not of the text sent to the pane, which
/// would have to be wrapped again to be found. A resize re-wraps the
/// rows, and a body cut off at the top is then found only after its
/// header has shown again.
pub fn received(rows: &[&str], seen: &[SeenBody]) -> (Vec<MessageSpan>, Vec<SeenBody>) {
    let lines = rows;
    let rows: Vec<Vec<char>> = rows.iter().map(|r| r.chars().collect()).collect();
    let whole = |from: usize, to: usize| -> Vec<String> { lines[from..to].iter().map(|l| l.trim_end().to_string()).collect() };
    let mut spans = Vec::new();
    let mut bodies = Vec::new();
    let pinned_col = rows.first().and_then(|top| pinned(top));
    if let Some(col) = pinned_col {
        spans.push(span(0, &rows[0], col));
    }
    let top = usize::from(pinned_col.is_some());
    let mut i = top;
    while i < rows.len() {
        let Some(col) = text_column(&rows[i]) else {
            i += 1;
            continue;
        };
        let bare = !rows[i].iter().take(col).any(|c| GUTTER.contains(c));
        if bare && i > 0 && !rows[i - 1].iter().all(|&c| c.is_whitespace() || c == '─' || c == '━') {
            i += 1;
            continue;
        }
        let first = text(&rows[i], col);
        let header_rows = if is_header(&first) {
            1
        } else if rows.get(i + 1).is_some_and(|next| {
            text_column(next) == Some(col) && is_header(&format!("{first} {}", text(next, col)))
        }) {
            2
        } else {
            i += 1;
            continue;
        };
        let mut row = i;
        while row < i + header_rows {
            spans.push(span(row, &rows[row], col));
            row += 1;
        }
        while goes_on_body(&rows, row, col) {
            spans.push(span(row, &rows[row], col));
            row += 1;
        }
        bodies.push(SeenBody { rows: whole(i + header_rows, row), open: cut_off(&rows, row) });
        i = row;
    }
    let end = spans.iter().map(|s| s.row).find(|&r| r >= top).unwrap_or(rows.len());
    let col = rows.get(top).and_then(|row| text_column(row)).unwrap_or(0);
    let ends_a_body = |run: usize| !goes_on_body(&rows, top + run, col);
    // Each run as (its rows, with what it learned of an open body).
    let mut best: (usize, Option<SeenBody>) = (0, None);
    for body in seen {
        let deepest = body.rows.iter().filter_map(|r| text_column(&r.chars().collect::<Vec<_>>())).max();
        for (k, run) in runs(&lines[top..end], &body.rows).enumerate() {
            let candidate = if body.open && run >= 2 && k + run == body.rows.len() {
                let mut rows_end = top + run;
                while rows_end < end && goes_on_body(&rows, rows_end, col) && text_column(&rows[rows_end]) <= deepest {
                    rows_end += 1;
                }
                let stopped_deeper = rows_end < end && goes_on_body(&rows, rows_end, col);
                let mut rows_seen = body.rows.clone();
                rows_seen.extend(whole(top + run, rows_end));
                (rows_end - top, Some(SeenBody { rows: rows_seen, open: stopped_deeper || cut_off(&rows, rows_end) }))
            } else if ends_a_body(run) {
                (run, None)
            } else {
                continue;
            };
            if candidate.0 > best.0 {
                best = candidate;
            }
        }
    }
    let (run, learned) = best;
    let found = (top..top + run).map(|row| span(row, &rows[row], text_column(&rows[row]).unwrap_or(0)));
    spans.splice(top..top, found);
    bodies.splice(0..0, learned);
    (spans, remember(seen, bodies))
}

/// A message's body as [`received`] saw it under its header: its rows
/// whole, trailing spaces off, and whether it may go on past them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenBody {
    pub rows: Vec<String>,
    pub open: bool,
}

/// How many bodies [`received`] remembers, the last ones seen.
pub const SEEN_MESSAGES: usize = 20;

/// For each row of `body` to start from, how many of `rows`, from the
/// first, equal consecutive rows of it.
fn runs<'a>(rows: &'a [&str], body: &'a [String]) -> impl Iterator<Item = usize> + 'a {
    (0..body.len()).map(|k| rows.iter().zip(&body[k..]).take_while(|(row, b)| row.trim_end() == b.as_str()).count())
}

/// Whether a body that stopped above row `i` may go on past what shows:
/// at the rows' end, on a rule (`─`, `━`), or on a row drawn over the
/// conversation ([`over_conversation`]). Claude Code's full-screen view
/// draws its input box's rule right under the conversation, so a body cut
/// by the conversation's viewport stops there, not at the screen's end.
/// Pi ends each message on a rule too, which is mostly harmless: an open
/// body is extended only by body rows right after its last row, and under
/// a Pi message that row is the rule again. But a Pi body so stays open
/// for good, and the agent's own output repeating its last two rows at the
/// top, then going on body-shaped, is colored on.
fn cut_off(rows: &[Vec<char>], i: usize) -> bool {
    rows.get(i).is_none_or(|row| is_rule(row)) || over_conversation(rows, i)
}

fn is_rule(row: &[char]) -> bool {
    matches!(row.iter().find(|c| !c.is_whitespace()), Some('─' | '━'))
}

/// Whether row `i` can be a row of a body whose text is at `col`: text
/// there or right of it, with only gutter before it, that is not Claude
/// Code's: a tool's output (`⎿`), its reply (`⏺`), or a row drawn over
/// the conversation.
fn goes_on_body(rows: &[Vec<char>], i: usize, col: usize) -> bool {
    let Some(line) = rows.get(i) else { return false };
    text_column(line).is_some_and(|at| at >= col && !matches!(line[at], '⎿' | '⏺')) && !over_conversation(rows, i)
}

/// Whether row `i` is one Claude Code draws over the end of the
/// conversation: its update notice, alone or after a `·`, right above the
/// input box's rule, or its `1 new message (click) ↓` pill, over the row
/// above either. Only there, so a message quoting one is not cut.
fn over_conversation(rows: &[Vec<char>], i: usize) -> bool {
    let above_rule = |i: usize| rows.get(i + 1).is_some_and(|next| is_rule(next));
    let notice = |i: usize| {
        let text = rows.get(i).map(|row| text(row, 0)).unwrap_or_default();
        above_rule(i) && (text.trim_start().starts_with(UPDATE_NOTICE) || text.contains(&format!("· {UPDATE_NOTICE}")))
    };
    let pill = |i: usize| {
        let text = rows.get(i).map(|row| text(row, 0)).unwrap_or_default();
        text.split_once(" new message").is_some_and(|(_, rest)| rest.contains("(click) ↓"))
    };
    notice(i) || (pill(i) && (above_rule(i) || notice(i + 1)))
}

const UPDATE_NOTICE: &str = "✔ Update installed";

/// `seen` with `bodies` added: one that a seen body begins replaces it,
/// open or not as now seen; one that begins a seen body is already there;
/// any other is appended.
fn remember(seen: &[SeenBody], bodies: Vec<SeenBody>) -> Vec<SeenBody> {
    let mut seen = seen.to_vec();
    for body in bodies.into_iter().filter(|b| !b.rows.is_empty()) {
        if let Some(older) = seen.iter_mut().find(|s| body.rows.starts_with(&s.rows)) {
            *older = body;
        } else if !seen.iter().any(|s| s.rows.starts_with(&body.rows)) {
            seen.push(body);
        }
    }
    let excess = seen.len().saturating_sub(SEEN_MESSAGES);
    seen.drain(..excess);
    seen
}

fn is_gutter(c: char) -> bool {
    c.is_whitespace() || GUTTER.contains(&c)
}

/// Where a row's text starts, after its gutter; none for a blank row.
fn text_column(row: &[char]) -> Option<usize> {
    row.iter().position(|&c| !is_gutter(c))
}

/// A row's text from `col`, trailing spaces off.
fn text(row: &[char], col: usize) -> String {
    row.iter().skip(col).collect::<String>().trim_end().to_string()
}

/// Whether `text`, a row's text from its column, trailing spaces off, is a
/// header: the header alone, or the header, one space and the message's
/// first line, as it is typed to a Codex that reads keys ([`keystrokes`]).
fn is_header(text: &str) -> bool {
    let Some((name, rest)) = text.strip_prefix(HEADER_START).and_then(|rest| rest.split_once(HEADER_END)) else {
        return false;
    };
    let first_line = || rest.strip_prefix(' ').is_some_and(|line| line.starts_with(|c: char| !c.is_whitespace()));
    !name.is_empty() && !name.contains(['[', ']']) && (rest.is_empty() || first_line())
}

/// Where the text of a pinned prompt starts: Claude Code's `❯`, then a
/// header with more text after it on the same row. Claude Code's glyph
/// alone: a header with text after it is also how a Codex reading keys
/// shows a message ([`keystrokes`]), under Codex's `›`, and there it is the
/// header of the rows under it. Claude Code is never typed that form, so
/// on its `❯` the form is the pinned row.
fn pinned(row: &[char]) -> Option<usize> {
    let col = text_column(row)?;
    if !row.iter().take(col).any(|&c| c == '❯') {
        return None;
    }
    let text = text(row, col);
    let end = text.find(HEADER_END)? + HEADER_END.len();
    let rest = text[end..].strip_prefix(' ')?;
    (is_header(&text[..end]) && !rest.is_empty()).then_some(col)
}

/// A row's span from its text at or after `col` to its last non-blank char.
fn span(row: usize, line: &[char], col: usize) -> MessageSpan {
    let start = col + line.iter().skip(col).take_while(|c| c.is_whitespace()).count();
    let end = line.iter().rposition(|c| !c.is_whitespace()).map_or(start, |e| e + 1);
    MessageSpan { row, start, end }
}

/// How long to wait between what is typed and its Enter, so the Enter
/// comes on its own read and submits rather than joining the text.
///
/// Pi (1.3.0) and OpenCode (2.0.31) need none: in a PTY, each submitted a
/// bracketed paste as one message with the Enter in the same write, 0 ms
/// after it, or 120 ms after a 3000-character paste. They get the default.
///
/// Codex needs longer. Where it gets no bracketed paste (Windows' console
/// input gives it none), plain characters handled 8 ms apart or less
/// (`PASTE_BURST_CHAR_INTERVAL`) are a paste burst, and an Enter during
/// one, or within 120 ms of its last character
/// (`PASTE_ENTER_SUPPRESS_WINDOW`), is a newline in the input box. On
/// Windows a burst ends only after 60 ms with nothing typed
/// (`PASTE_BURST_ACTIVE_IDLE_TIMEOUT`), all in codex-rs
/// `tui/src/bottom_pane/paste_burst.rs`. Those times are when Codex
/// handles each key, not when it arrived, so for a long message the gap
/// must count from the burst's flush, not from the write: the app waits
/// for the flush on Codex's screen first, and 400 ms from there leaves
/// more than the whole 180 ms window again. `/new`, four plain characters
/// in one write, is short enough for 400 ms from the write.
pub fn enter_delay(harness: Option<cmux_protocol::Harness>) -> std::time::Duration {
    use std::time::Duration;
    match harness {
        Some(cmux_protocol::Harness::Codex) => Duration::from_millis(400),
        _ => Duration::from_millis(120),
    }
}

/// How long the app gives Codex to show a paste of `chars` characters
/// before its Enter goes anyway ([`PasteWatch`] says why it waits at all).
/// Measured on Windows with Codex 0.167.0, a paste shows about 0.5 ms per
/// character after the write (5075 characters took some 2.5 s); 2 ms is
/// four times that, for slower machines, on top of 5 s for the rest.
pub fn paste_wait(chars: usize) -> std::time::Duration {
    std::time::Duration::from_secs(5) + std::time::Duration::from_millis(2) * chars as u32
}

/// Whether a paste has landed in an agent's input box, by its screen: the
/// screen read before the paste, then each read after it.
///
/// Codex on Windows gets no bracketed paste, so each character is a key
/// event, and its paste-burst guard times them by when it handles them,
/// not when they arrived. A long message takes it longer than any fixed
/// gap to work through, and an Enter queued behind the text lands inside
/// the burst and becomes a newline: the message sits unsent. Codex redraws
/// its input box once the burst flushes — the text, or `[Pasted Content N
/// chars]` — so an input box that changed and then held still is that
/// flush, and [`enter_delay`] counts from there.
///
/// Only the input box is compared, from its line to the end of the screen.
/// A working Codex redraws a status line above it every second (a timer, a
/// spinner), and two reads of the whole screen could match each other, and
/// differ from the one before, while the burst is still being worked
/// through. A screen with no input box line is compared whole.
#[derive(Debug, Clone)]
pub struct PasteWatch {
    before: String,
    last: Option<String>,
}

impl PasteWatch {
    pub fn new(before: String) -> Self {
        PasteWatch { before: input_box(&before).to_string(), last: None }
    }

    /// One read of the screen: true once its input box differs from the one
    /// before the paste and is the same as on the read before this one.
    pub fn landed(&mut self, screen: &str) -> bool {
        let shown = input_box(screen);
        let still = self.last.as_deref() == Some(shown);
        self.last = Some(shown.to_string());
        still && shown != self.before
    }
}

/// `screen` from its last selection line on (see [`showing`]), or all of
/// it when it has none.
fn input_box(screen: &str) -> &str {
    selection_line(screen).map_or(screen, |at| &screen[at..])
}

/// Whether a message typed into an agent's input box, then Enter, is
/// still there, unsent, from the screen `before` the paste, once it
/// `pasted` (before the Enter), and `now`. Where the box has a glyph
/// (`❯`, `›`, `>`), by its first line: a footer ticks, a long paste shows
/// as a placeholder (`[Pasted Content 1700 chars]`), and an Enter taken as
/// part of the paste only adds a line under it, but the line the message
/// went in on stays as it was until the message goes. Where it has none
/// (Pi, OpenCode, agy), by the whole screen: one that has not changed at
/// all since the paste took nothing in. Not judged — never "still there" —
/// when the paste changed nothing to go by.
pub fn still_in_box(before: &str, pasted: &str, now: &str) -> bool {
    let line = |screen: &str| selection_line(screen).map(|at| screen[at..].lines().next().unwrap_or_default().trim_end().to_string());
    match line(pasted) {
        Some(typed) if line(before).as_ref() != Some(&typed) => line(now).as_ref() == Some(&typed),
        Some(_) => false,
        None => pasted.trim_end() != before.trim_end() && now.trim_end() == pasted.trim_end(),
    }
}

/// Whether a message typed, then Enter, went in, from the screens as
/// [`still_in_box`] takes them: out of its box, or the agent at work now
/// where it was not once pasted — a turn started (Codex's status line).
pub fn typed_went_in(before: &str, pasted: &str, now: &str, harness: Option<cmux_protocol::Harness>) -> bool {
    !still_in_box(before, pasted, now) || (at_work_on_screen(now, harness) && !at_work_on_screen(pasted, harness))
}

/// Where `screen`'s last selection line starts: a glyph (Claude Code's
/// `❯`, Codex's `›`, or the ASCII `>` some of Codex's menus draw) alone or
/// before a space.
fn selection_line(screen: &str) -> Option<usize> {
    let mut found = None;
    let mut at = 0;
    for line in screen.split_inclusive('\n') {
        let mut chars = line.trim().chars();
        if matches!(chars.next(), Some('❯' | '›' | '>')) && chars.next().is_none_or(char::is_whitespace) {
            found = Some(at);
        }
        at += line.len();
    }
    found
}

/// The line that starts `harness` on a new conversation, typed as plain
/// keystrokes: a slash command pasted is text in the prompt, not a command.
/// The process keeps running, so what it was launched with — a role's
/// prompt, Claude Code's `--append-system-prompt-file`, Codex's `-c
/// developer_instructions` — holds for the new conversation too.
pub fn clear_line(harness: Option<cmux_protocol::Harness>) -> Result<&'static str, String> {
    use cmux_protocol::Harness;
    match harness {
        Some(Harness::Claude) => Ok("/clear"),
        // Codex's own `/clear` also wipes the terminal; `/new` is the one
        // that only starts over.
        Some(Harness::Codex) => Ok("/new"),
        // Each starts a new session in the same process, keeping what it
        // was started with: Pi's `--append-system-prompt`, an OpenCode
        // role's agent (its prompt and model). Both seen on the requests
        // they sent next.
        Some(Harness::Pi | Harness::OpenCode) => Ok("/new"),
        // agy 1.5's `/clear` ("Clear conversation and start a new one",
        // `/new` its alias): its own process, so a role's prompt variable
        // is still there for the new conversation's SessionStart hook.
        Some(Harness::Antigravity) => Ok("/clear"),
        Some(other) => Err(format!("{} has no new-conversation command Mirador knows", other.label())),
        None => Err("its harness is not known".into()),
    }
}

/// Claude Code's own send-now chord, `chat:sendNow`'s default binding that
/// a terminal can type (its other one, `ctrl+enter`, it cannot).
const SEND_NOW_DEFAULT: &str = "ctrl+x ctrl+s";

/// The keys that make a working Claude Code take the message queued in
/// its input box now, at its next tool call, rather than once its turn
/// ends: its `chat:sendNow`, read from `keybindings` — the contents of
/// `~/.claude/keybindings.json`, `None` when there is none.
///
/// A key the person bound to `chat:sendNow` in the `Chat` context wins,
/// the first in the file that a terminal can type: control letters, alone
/// or chorded (`ctrl+x ctrl+s` is `0x18 0x13`). `ctrl+enter`, `shift`,
/// `meta` and the rest have no bytes a plain terminal sends, so they are
/// passed over rather than given an encoding Claude Code may not read.
/// With none, the default chord, unless the person unbound it — set it to
/// `null` or another action — which is an error that says what to bind.
/// A file that is not JSON, or not shaped as Claude Code's, Claude Code
/// ignores for its defaults, and so does this.
pub fn send_now_keys(keybindings: Option<&str>) -> Result<Vec<u8>, String> {
    // A later block's binding of a key replaces an earlier one's, as a
    // later key does in one JSON object.
    let mut chat: Vec<(String, Option<String>)> = Vec::new();
    let file = keybindings.and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok());
    let blocks = file.as_ref().and_then(|f| f.get("bindings")).and_then(|b| b.as_array());
    for block in blocks.into_iter().flatten() {
        if block.get("context").and_then(|c| c.as_str()) != Some("Chat") {
            continue;
        }
        for (key, action) in block.get("bindings").and_then(|b| b.as_object()).into_iter().flatten() {
            let key = normal_keys(key);
            chat.retain(|(k, _)| *k != key);
            chat.push((key, action.as_str().map(str::to_string)));
        }
    }
    let send_now = chat.iter().filter(|(_, action)| action.as_deref() == Some("chat:sendNow"));
    if let Some(bytes) = send_now.filter_map(|(key, _)| terminal_bytes(key)).next() {
        return Ok(bytes);
    }
    if chat.iter().any(|(key, _)| key == SEND_NOW_DEFAULT) {
        return Err(format!(
            "Claude Code's send-now has no key a terminal can type: {SEND_NOW_DEFAULT} is unbound. Bind one, such as \"{SEND_NOW_DEFAULT}\", to \"chat:sendNow\" in the Chat context of ~/.claude/keybindings.json"
        ));
    }
    Ok(terminal_bytes(SEND_NOW_DEFAULT).expect("the default is control letters"))
}

/// `keys` as Claude Code compares them: lower case, `control` as `ctrl`,
/// one space between a chord's keystrokes.
fn normal_keys(keys: &str) -> String {
    let strokes = keys.split_whitespace().map(|stroke| {
        stroke.to_lowercase().split('+').map(|part| if part == "control" { "ctrl" } else { part }).collect::<Vec<_>>().join("+")
    });
    strokes.collect::<Vec<_>>().join(" ")
}

/// The bytes a terminal sends for `keys`, when each keystroke is a control
/// letter. Not `ctrl+c`, `ctrl+d`, `ctrl+h`, `ctrl+i` or `ctrl+m`, which
/// Claude Code refuses to bind: they interrupt, exit, or are Backspace,
/// Tab and Enter.
fn terminal_bytes(keys: &str) -> Option<Vec<u8>> {
    keys.split(' ')
        .map(|stroke| match stroke.strip_prefix("ctrl+")?.as_bytes() {
            [letter @ b'a'..=b'z'] if !b"cdhim".contains(letter) => Some(letter & 0x1f),
            _ => None,
        })
        .collect()
}

/// Whether a pane's `agent_session` goes when [`clear_line`] is typed
/// there: the harnesses whose new conversation is not the one recorded,
/// nor learned at once — Pi's and OpenCode's `/new`, agy's `/clear` (its
/// next SessionStart hook records the new one). Claude Code's hooks and
/// Codex's notify record theirs as they come.
pub fn clear_drops_record(harness: Option<cmux_protocol::Harness>) -> bool {
    use cmux_protocol::Harness;
    matches!(harness, Some(Harness::Pi | Harness::OpenCode | Harness::Antigravity))
}

/// What an agent's screen offers to type into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Showing<'a> {
    /// Its input box: what is typed goes in as a message.
    Composer,
    /// A menu, with this row selected: an Enter would pick it. Such a
    /// dialog — Codex's update prompt or an approval, Claude Code's own
    /// questions — sets no status a hook reports.
    Choice(&'a str),
    /// Neither: still starting, or a screen of its own (a logo, a
    /// welcome) that a keypress may turn into something else.
    Neither,
}

/// What `screen` shows, judged the way `harness` draws: Pi, OpenCode and
/// agy by their own input boxes and menus ([`pi_showing`],
/// [`opencode_showing`], [`agy_showing`]), any other by its selection
/// glyph ([`showing`]).
pub fn showing_in(screen: &str, harness: Option<cmux_protocol::Harness>) -> Showing<'_> {
    match harness {
        Some(cmux_protocol::Harness::Pi) => pi_showing(screen),
        Some(cmux_protocol::Harness::OpenCode) => opencode_showing(screen),
        Some(cmux_protocol::Harness::Antigravity) => agy_showing(screen),
        _ => showing(screen),
    }
}

/// Whether `screen` shows a Codex agent at work on a turn, which a
/// message typed now would steer (#246): Codex keeps its input box up
/// while it works, and Enter there goes into the running turn. What says
/// it is at work is its status line, among the lines just above the box
/// (the last of them not blank): `• Working (2s • esc to interrupt)`,
/// its first words changing with what it does — the parenthesis, which a
/// bullet of its answer saying the same words lacks. A blank line usually
/// parts it from the transcript and a `└ Tip: …` may follow it, wrapped
/// in a narrow pane, so it is looked for anywhere among them. Wrapped
/// itself, its parenthesis opened and not closed, it is read on with its
/// next line; wrapped before its parenthesis, it is missed. Any other
/// harness: no. Claude Code takes a message typed
/// mid-turn at its next tool call. agy keeps a message typed mid-turn and
/// runs it after the turn (its `queuedMessages` setting, `queue` by
/// default), so it needs no holding either.
pub fn at_work_on_screen(screen: &str, harness: Option<cmux_protocol::Harness>) -> bool {
    if harness != Some(cmux_protocol::Harness::Codex) {
        return false;
    }
    let Some(at) = selection_line(screen) else { return false };
    let above: Vec<&str> = screen[..at].lines().collect();
    let Some(last) = above.iter().rposition(|l| !l.trim().is_empty()) else { return false };
    let first = above[..last].iter().rposition(|l| l.trim().is_empty()).map_or(0, |i| i + 1);
    (first..=last).any(|i| {
        let mut line = above[i].trim().to_string();
        if i < last && line.contains('(') && !line.contains(')') {
            line = format!("{line} {}", above[i + 1].trim());
        }
        line.starts_with('•') && line.contains("esc to interrupt)")
    })
}

/// Pi (1.3.0) has no selection glyph on its input box: the box is what is
/// between its last two rules (lines of `─`, the upper one reading `── ⠹
/// Working ──` while it works), with its footer — the directory, the
/// tokens and the model — below. Its menus are drawn between two rules too
/// (its project-trust question), their selected row marked `→ `, and with
/// nothing below the last rule; or in the box's own place, its pickers —
/// a model's, a setting's, a login's with `→ `, `/resume`'s sessions with
/// `› `. The commands listed while `/` is typed show under the box, not
/// in it, so they are no menu here.
fn pi_showing(screen: &str) -> Showing<'_> {
    let lines: Vec<&str> = screen.lines().collect();
    let is_rule = |l: &str| {
        let l = l.trim();
        l.starts_with("──") && l.ends_with('─')
    };
    let rules: Vec<usize> = (0..lines.len()).filter(|&i| is_rule(lines[i])).collect();
    let [.., top, bottom] = rules[..] else { return Showing::Neither };
    if let Some(row) = lines[top + 1..bottom].iter().map(|l| l.trim()).find(|l| l.starts_with("→ ") || l.starts_with("› ")) {
        return Showing::Choice(row);
    }
    if lines[bottom + 1..].iter().any(|l| !l.trim().is_empty()) {
        Showing::Composer
    } else {
        Showing::Neither
    }
}

/// OpenCode (2.0.31) draws its input box with a bar down its left (`┃`),
/// the agent and model on its last line (`┃  Build · Qwen Local`), and a
/// bottom edge of `╹▀▀▀…`. A permission it asks for takes the box's place:
/// `△ Permission required`, then `Allow once   Always allow   Reject` with
/// `⇆ select  enter confirm` beside it. Its other dialogs — the command
/// palette, `/models`, `/sessions`, `/themes` — are drawn over the box,
/// which still shows behind them, so they are looked for first: each has
/// a title row ending in `esc` (`Commands … esc`), which neither the box
/// nor a working one (`esc interrupt`, mid-line) has.
fn opencode_showing(screen: &str) -> Showing<'_> {
    if let Some(row) = screen.lines().map(str::trim).find(|l| l.ends_with(" esc")) {
        return Showing::Choice(row);
    }
    if let Some(row) = screen.lines().map(str::trim).find(|l| l.contains("enter confirm")) {
        return Showing::Choice(row);
    }
    if screen.lines().any(|l| l.trim().starts_with("╹▀")) {
        Showing::Composer
    } else {
        Showing::Neither
    }
}

/// agy (1.5.24) draws inline, not on the alternate screen: its input box
/// is a `> ` line between two rules of `─` across the terminal, with its
/// footer below — one line, `? for shortcuts` (`esc to cancel` while it
/// works) then its mode and model, `auto · Gemini 4 Hydrogen · high`. It
/// keeps the box while it works, a spinner line above it. A menu ends with
/// a `↑/↓ Navigate` line, its selected row marked `> ` (its trust
/// question: `> Yes, I trust this folder`, then `↑/↓ Navigate · enter
/// Confirm`).
///
/// Its permission prompt for a tool has not been seen. Drawn inline, it
/// would come below the box it asks from, so the box counts only when it
/// is the last thing drawn: nothing under its lower rule but that one
/// footer line. Anything more is not the box — the commands listed while
/// `/` is typed included, which only a person's draft shows.
fn agy_showing(screen: &str) -> Showing<'_> {
    let lines: Vec<&str> = screen.lines().collect();
    if let Some(nav) = lines.iter().rposition(|l| l.contains("↑/↓ Navigate") && !l.contains("tab Complete")) {
        if let Some(row) = lines[..nav].iter().rev().map(|l| l.trim()).find(|l| l.starts_with("> ")) {
            return Showing::Choice(row);
        }
    }
    let is_rule = |l: &str| {
        let l = l.trim_end();
        l.chars().count() >= 20 && l.chars().all(|c| c == '─')
    };
    let rules: Vec<usize> = (0..lines.len()).filter(|&i| is_rule(lines[i])).collect();
    let [.., top, bottom] = rules[..] else { return Showing::Neither };
    let boxed = lines[top + 1..bottom].iter().any(|l| l.trim_start() == ">" || l.starts_with("> "));
    let below: Vec<&str> = lines[bottom + 1..].iter().copied().filter(|l| !l.trim().is_empty()).collect();
    match below[..] {
        [footer] if boxed && footer.contains(" · ") => Showing::Composer,
        _ => Showing::Neither,
    }
}

/// What `screen` shows, judged by its last selection line
/// ([`selection_line`]). A menu row has a number, a dot and a space after
/// the glyph (`❯ 1. Yes`); any other is the input box.
pub fn showing(screen: &str) -> Showing<'_> {
    // The last such line, not any: while the input box is up its line
    // (`❯ `, `› Ask Codex…`) is the last, below past messages echoed as
    // `› 1. do X`; a dialog takes its place, and then its cursor is the
    // last.
    let Some(at) = selection_line(screen) else {
        return Showing::Neither;
    };
    let line = screen[at..].lines().next().unwrap_or_default().trim();
    let mut rest = line.chars();
    rest.next();
    let rest = rest.as_str().trim_start();
    let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    if digits > 0 && rest[digits..].starts_with(". ") {
        Showing::Choice(line)
    } else {
        Showing::Composer
    }
}

/// Whether the input box on `screen` holds something typed and not yet
/// sent: a person's half-written prompt that a pasted message would be
/// merged into. `cursor` is the terminal's cursor, as (row, column) from 0,
/// the row indexing `screen`'s lines; `after_cursor` is its row from the
/// cursor on, its dim cells blanked.
///
/// Judged by the cursor and dimness, not the text. An empty box is not
/// empty on screen: Claude Code draws a placeholder after its `❯ ` in a
/// fresh session (`Try "how does styles.css work?"`), Codex one after its
/// `› ` (`Ask Codex to do anything`), and both read as text. But both park
/// the cursor right after the glyph and its space while the box is empty,
/// and after what was typed once it is not — further along the glyph's
/// line, or on a line below it for a draft of several lines. A draft whose
/// cursor was moved back to its start (Home, Ctrl+A) parks it there too;
/// what tells it from the placeholder is that both harnesses draw the
/// placeholder dim (`ESC[2m`) and what was typed at normal intensity. So
/// with the cursor after the glyph, anything not dim after it is a draft.
///
/// Only Claude Code and Codex, whose glyph this finds the box by, are
/// judged; any other harness, and a screen that is not showing an input
/// box, has no draft here.
pub fn has_draft(screen: &str, cursor: (usize, usize), after_cursor: &str, harness: Option<cmux_protocol::Harness>) -> bool {
    use cmux_protocol::Harness;
    if !matches!(harness, Some(Harness::Claude | Harness::Codex)) || showing(screen) != Showing::Composer {
        return false;
    }
    let Some(at) = selection_line(screen) else { return false };
    let row = screen[..at].matches('\n').count();
    let line = screen[at..].lines().next().unwrap_or_default();
    let glyph = line.chars().take_while(|c| c.is_whitespace()).count();
    cursor != (row, glyph + 2) || !after_cursor.trim().is_empty()
}

/// How long after the person last typed into a pane a message waits
/// before it is typed there: one typed in between would land in their
/// draft, which they may be about to send.
pub const TYPING_QUIET: std::time::Duration = std::time::Duration::from_secs(2);

/// Why the person is in the way of something typed into their agent's
/// pane: a draft in its input box ([`has_draft`]), or keys typed within
/// [`TYPING_QUIET`]. `None` when neither.
pub fn person_busy(draft: bool, typed_recently: bool) -> Option<&'static str> {
    if draft {
        Some("the person has a draft in its pane")
    } else if typed_recently {
        Some("the person is typing in its pane")
    } else {
        None
    }
}

/// Why a message is queued for its pane rather than typed now, as `mira
/// agent send` says it: the person is busy there ([`person_busy`]), the
/// agent is `at_work` on a turn, which the message would land in, or
/// `ahead` messages are queued before it, which keeps their order. The
/// person's reason is the one given when both hold: theirs is what the
/// sender can do something about. A message sent `now` (`--now`) is meant
/// for the turn at work, so that alone does not hold it; the person and
/// the messages ahead still do. `None` types it now.
pub fn queue_reason(draft: bool, typed_recently: bool, at_work: bool, now: bool, ahead: usize) -> Option<String> {
    let behind = match ahead {
        0 => String::new(),
        1 => "; 1 message is ahead of it".to_string(),
        n => format!("; {n} messages are ahead of it"),
    };
    match person_busy(draft, typed_recently) {
        Some(why) if draft => Some(format!("{why}; it goes in once that is sent or cleared{behind}")),
        Some(why) => Some(format!("{why}; it goes in once they stop and its input box is empty{behind}")),
        None if at_work && !now => Some(format!("it is at work; it goes in once its turn ends{behind}")),
        None if ahead > 0 => Some(behind.trim_start_matches("; ").to_string()),
        None => None,
    }
}

/// Whether `data`, written to a pane from its terminal, was typed by the
/// person — not only what the terminal sends of its own accord. xterm's
/// `onData` carries both: focus reports (`ESC[I`, `ESC[O`), mouse reports
/// (`ESC[<0;10;5M`, the older `ESC[M` and three bytes) and replies to a
/// program's queries (the cursor's position `ESC[5;1R`, device attributes
/// `ESC[?1;2c`, a mode's `ESC[?2004;1$y`, a window's size `ESC[8;24;80t`,
/// a status `ESC[0n`, OSC and DCS answers). Writes are coalesced, so one
/// may hold both; it is typing if anything but those is in it. An arrow or
/// a Backspace is typing: it edits a draft.
pub fn is_typing(data: &str) -> bool {
    let b = data.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] != 0x1b {
            return true;
        }
        match b.get(i + 1) {
            Some(b'[') => {
                let start = i + 2;
                let mut end = start;
                while end < b.len() && (0x20..=0x3f).contains(&b[end]) {
                    end += 1;
                }
                let Some(&last) = b.get(end) else { return true };
                let params = &b[start..end];
                let report = match last {
                    b'I' | b'O' => params.is_empty(),
                    b'M' if params.is_empty() => {
                        // X10 mouse: three bytes of its own follow.
                        end += 3;
                        true
                    }
                    b'M' | b'm' => params.first() == Some(&b'<'),
                    b'R' | b't' | b'n' => true,
                    b'c' => matches!(params.first(), Some(b'?' | b'>')),
                    b'y' => params.ends_with(b"$"),
                    _ => false,
                };
                if !report {
                    return true;
                }
                i = end + 1;
            }
            Some(b']' | b'P') => {
                // Up to its BEL or its string terminator, ESC \.
                let rest = &b[i + 2..];
                let bel = rest.iter().position(|&c| c == 0x07).map(|at| at + 1);
                let st = rest.windows(2).position(|w| w == b"\x1b\\").map(|at| at + 2);
                let Some(len) = [bel, st].into_iter().flatten().min() else { return true };
                i += 2 + len;
            }
            // Alt with a key, SS3's arrows and F1–F4, a lone Escape.
            _ => return true,
        }
    }
    false
}

/// The person's keystrokes held back from panes a handoff is typing into.
/// A message is a paste and, a moment later, an Enter; a key the person
/// presses in between would land inside the message and be sent with it
/// (#244: a trailing `u` went out that way). So while a pane is held, what
/// the person types into it is kept, in order, and handed back once the
/// Enter is written, to be typed after it.
///
/// Holds nest: two handoffs typing into one pane at once hand the keys
/// back only when the last of them is done.
#[derive(Debug, Default)]
pub struct KeyHold {
    held: std::collections::HashMap<String, (usize, Vec<u8>)>,
}

impl KeyHold {
    /// Starts holding `pane`'s keystrokes.
    pub fn hold(&mut self, pane: &str) {
        self.held.entry(pane.to_string()).or_default().0 += 1;
    }

    /// Keeps `bytes` typed into `pane` if it is held, and says so; false
    /// means they are to be written now.
    pub fn keep(&mut self, pane: &str, bytes: &[u8]) -> bool {
        let Some((_, kept)) = self.held.get_mut(pane) else { return false };
        kept.extend_from_slice(bytes);
        true
    }

    /// Ends one hold on `pane`: what was kept, in the order typed, once no
    /// hold is left on it; nothing while another is.
    pub fn release(&mut self, pane: &str) -> Vec<u8> {
        let Some((holds, _)) = self.held.get_mut(pane) else { return Vec::new() };
        *holds -= 1;
        if *holds > 0 {
            return Vec::new();
        }
        self.held.remove(pane).map(|(_, kept)| kept).unwrap_or_default()
    }
}

/// What `mira agent wait` has seen so far, and whether it is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Wait {
    pub started_ms: u64,
    pub seen_working: bool,
}

/// How a wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitEnd {
    /// It worked and stopped: its turn is over.
    Idle,
    /// It stopped to ask a person something.
    NeedsYou,
    /// Its agent is gone: the pane is a shell again, or closed.
    Exited,
    /// Its turn is over, with shells it started in the background still
    /// running.
    Background,
}

impl Wait {
    /// One look at the agent: `None` while it is gone (`present` false),
    /// else its status and when that last changed. Done once the agent has
    /// stopped *since the wait began* — seen working, or changed status
    /// after it — so a wait started just after a `send` does not end on the
    /// idle it had before the message arrived.
    pub fn observe(&mut self, present: bool, status: Option<AgentStatus>, since_ms: Option<u64>) -> Option<WaitEnd> {
        if !present {
            return Some(WaitEnd::Exited);
        }
        let changed_since = since_ms.is_some_and(|s| s >= self.started_ms);
        match status {
            Some(AgentStatus::Working) => {
                self.seen_working = true;
                None
            }
            Some(AgentStatus::Idle) if self.seen_working || changed_since => Some(WaitEnd::Idle),
            Some(AgentStatus::Background) if self.seen_working || changed_since => Some(WaitEnd::Background),
            Some(AgentStatus::NeedsYou) if self.seen_working || changed_since => Some(WaitEnd::NeedsYou),
            _ => None,
        }
    }
}

/// One look at a message handed to Codex, for `send --wait`, which waits
/// for the turn that carried it rather than for the agent's status: other
/// turns, the person's or other messages', start and stop around it. Done
/// when that turn ended (`finished`), when its Codex stopped first
/// (`dropped`, as `Exited`), or when the agent asks a person something
/// after the message was sent at `sent_ms`, as any wait ends then.
pub fn handed_wait(finished: bool, dropped: bool, status: Option<AgentStatus>, since_ms: Option<u64>, sent_ms: u64) -> Option<WaitEnd> {
    if finished {
        Some(WaitEnd::Idle)
    } else if dropped {
        Some(WaitEnd::Exited)
    } else if status == Some(AgentStatus::NeedsYou) && since_ms.is_some_and(|s| s >= sent_ms) {
        Some(WaitEnd::NeedsYou)
    } else {
        None
    }
}

/// The messages handed to one pane's Codex with `codex queue`, oldest
/// first, from the hand-over until the turn carrying each ends: which turn
/// that is, matched by Codex's turn id once its start is seen, else by the
/// text sent, never by arrival order — Codex runs them whenever it gets to
/// them, and the notifies of turns ending in the same second reach the app
/// out of order. The rollout tells a turn's start and end, the notify its
/// end, each in its own time and either first, so a turn that has ended is
/// remembered: its start read late, or its end told twice, takes nothing.
#[derive(Debug, Default)]
pub struct HandedTurns {
    messages: Vec<HandedMessage>,
    /// Turns that ended lately, oldest first.
    ended: std::collections::VecDeque<String>,
}

#[derive(Debug)]
struct HandedMessage {
    id: u64,
    sent: String,
    /// Started in a turn, which the rollout named or did not.
    started: Option<Option<String>>,
}

/// How many ended turns a [`HandedTurns`] remembers: more than can end
/// between a turn's end and the slower of its two reports.
const ENDED_KEPT: usize = 64;

impl HandedTurns {
    /// Message `id`, `sent` (from [`message_text`]), handed to the Codex.
    pub fn hand(&mut self, id: u64, sent: &str) {
        self.messages.push(HandedMessage { id, sent: sent.to_string(), started: None });
    }

    /// Forgets message `id`: `codex queue` did not take it after all.
    pub fn unhand(&mut self, id: u64) {
        self.messages.retain(|m| m.id != id);
    }

    pub fn holds(&self, id: u64) -> bool {
        self.messages.iter().any(|m| m.id == id)
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// Every message still held, taken: its Codex is gone.
    pub fn drop_all(&mut self) -> Vec<u64> {
        self.messages.drain(..).map(|m| m.id).collect()
    }

    /// A turn started on `prompt` (the rollout's): the message it carries,
    /// if any — the oldest not started yet whose text it is — now known to
    /// run in `turn`. None for a turn that already ended: its end, told
    /// first, took what it carried.
    pub fn start(&mut self, prompt: &str, turn: Option<&str>) -> Option<u64> {
        if turn.is_some_and(|t| self.ended.iter().any(|e| e == t)) {
            return None;
        }
        let m = self.messages.iter_mut().find(|m| m.started.is_none() && turn_carries(prompt, &m.sent))?;
        m.started = Some(turn.map(String::from));
        Some(m.id)
    }

    /// Turn `turn` ended, its user messages `inputs` (a notify's
    /// `input-messages`; None from the rollout, which tells only the end):
    /// the messages it carried, taken. First those whose start named this
    /// turn; then, for each input none of those accounts for, the oldest
    /// message not yet started (or started in a turn not named) whose text
    /// it is — one message an input. A notify with no inputs at all comes
    /// from a `mira` older than them, which a remote Codex started before an
    /// app update still runs: a real turn always has its prompt, and there
    /// arrival order is all there is, so the oldest such message is taken.
    pub fn end(&mut self, turn: Option<&str>, inputs: Option<&[String]>) -> Vec<u64> {
        if let Some(t) = turn {
            if self.ended.iter().any(|e| e == t) {
                return Vec::new();
            }
            if self.ended.len() == ENDED_KEPT {
                self.ended.pop_front();
            }
            self.ended.push_back(t.to_string());
        }
        let mut taken: Vec<usize> = (0..self.messages.len())
            .filter(|&i| turn.is_some() && self.messages[i].started.as_ref().is_some_and(|s| s.as_deref() == turn))
            .collect();
        if let Some(inputs) = inputs {
            let mut left: Vec<&String> = inputs.iter().collect();
            for &i in &taken {
                if let Some(at) = left.iter().position(|input| turn_carries(input, &self.messages[i].sent)) {
                    left.remove(at);
                }
            }
            let open = |m: &HandedMessage| m.started.as_ref().is_none_or(|s| s.is_none());
            for input in left {
                let found = (0..self.messages.len()).find(|&i| !taken.contains(&i) && open(&self.messages[i]) && turn_carries(input, &self.messages[i].sent));
                taken.extend(found);
            }
            if inputs.is_empty() && taken.is_empty() {
                taken.extend((0..self.messages.len()).find(|&i| open(&self.messages[i])));
            }
        }
        taken.sort_unstable();
        taken.into_iter().rev().map(|i| self.messages.remove(i).id).rev().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(pane: &str, member: Option<&str>, session: Option<&str>, role: Option<&str>) -> Candidate {
        Candidate {
            pane: pane.into(),
            member: member.map(String::from),
            session: session.map(String::from),
            role: role.map(String::from),
        }
    }

    #[test]
    fn only_an_agent_with_nothing_running_is_ended_unless_forced() {
        for status in [AgentStatus::Working, AgentStatus::Background] {
            assert!(can_end(Some(status), false).unwrap_err().contains("--force"), "{status:?}");
            assert_eq!(can_end(Some(status), true), Ok(()), "{status:?}");
        }
        assert_eq!(can_end(Some(AgentStatus::Idle), false), Ok(()));
        assert_eq!(can_end(None, false), Ok(()), "no hook said anything of it");
    }

    #[test]
    fn finds_a_teammate_by_name() {
        let tab = [
            c("p1", Some("planner"), Some("planner"), Some("planner")),
            c("p2", Some("reviewer-1"), Some("reviewer-1"), Some("reviewer")),
            c("p3", Some("reviewer-2"), Some("reviewer-2"), Some("reviewer")),
            c("p4", None, Some("Fix the flaky test"), None),
        ];
        assert_eq!(resolve("reviewer-2", &tab, None), Ok("p3".into()));
        assert_eq!(resolve(" planner ", &tab, None), Ok("p1".into()));
        assert_eq!(resolve("Fix the flaky test", &tab, None), Ok("p4".into()));
        let two = resolve("reviewer", &tab, None).unwrap_err();
        assert!(two.contains("more than one") && two.contains("reviewer-1, reviewer-2"), "{two}");
        let none = resolve("gate", &tab, None).unwrap_err();
        assert!(none.contains("no agent `gate`") && none.contains("planner"), "{none}");
        assert!(resolve("x", &[], None).unwrap_err().contains("there are none"));
        // A member's name wins over another agent's role of the same word.
        let mixed = [c("a", Some("dev"), None, Some("x")), c("b", None, None, Some("dev"))];
        assert_eq!(resolve("dev", &mixed, None), Ok("a".into()));
    }

    /// A miss in the sender's tab points at the form that reaches another
    /// tab's team; a miss in a named team's tab says which team.
    #[test]
    fn a_miss_says_where_it_looked() {
        let tab = [c("p1", Some("planner"), None, Some("planner"))];
        let here = resolve("lead", &tab, None).unwrap_err();
        assert_eq!(here, "no agent `lead` in this tab (there are: planner); `<team>/<name>` reaches another tab's team");
        let there = resolve("lead", &tab, Some("omakase")).unwrap_err();
        assert_eq!(there, "team `omakase` has no agent `lead` (there are: planner)");
        assert_eq!(resolve("lead", &[], Some("omakase")).unwrap_err(), "team `omakase` has no agent `lead` — there are none");
    }

    #[test]
    fn refuses_an_agent_waiting_on_a_person() {
        assert!(can_receive(Some(AgentStatus::NeedsYou), false).is_err());
        assert!(can_receive(Some(AgentStatus::NeedsYou), true).is_ok());
        assert!(can_receive(Some(AgentStatus::Working), false).is_ok());
        assert!(can_receive(None, false).is_ok());
    }

    #[test]
    fn waits_for_an_agent_that_has_not_started_yet() {
        use std::time::Duration;
        use Readiness::*;
        let grace = crate::agents::START_GRACE;
        assert_eq!(readiness(false, false, None, true), NotAgent);
        assert_eq!(readiness(true, true, None, true), Ready);
        // Launched or restored, its shell still to type it in.
        assert_eq!(readiness(true, false, Some(Duration::from_millis(300)), true), Starting);
        assert_eq!(readiness(true, false, Some(grace), true), NeverStarted);
        // Seen once, then started again (`team restart`): live wins.
        assert_eq!(readiness(true, true, Some(Duration::ZERO), true), Ready);
        assert_eq!(readiness(true, false, None, true), Ready);
        // Windows sees no process: never waited for, as before.
        assert_eq!(readiness(true, false, Some(Duration::ZERO), false), Ready);
        assert_eq!(readiness(true, false, Some(grace), false), Ready);
    }

    #[test]
    fn types_the_message_as_one_paste() {
        let (paste, enter) = keystrokes("Tests pass.\nPlease review\tsrc/auth.rs", Some("dev-1"), None, false).unwrap();
        assert_eq!(
            String::from_utf8(paste).unwrap(),
            "\x1b[200~[message from dev-1, via mira agent send]\nTests pass.\nPlease review  src/auth.rs\x1b[201~"
        );
        assert_eq!(enter, b"\r");
        // An escape cannot end the paste early and type the rest.
        let (evil, _) = keystrokes("hi\x1b[201~\rrm -rf ~\x03", None, None, false).unwrap();
        let evil = String::from_utf8(evil).unwrap();
        assert_eq!(evil, "\x1b[200~hi[201~rm -rf ~\x1b[201~");
        assert_eq!(evil.matches('\x1b').count(), 2);
        assert!(keystrokes(" \n\x07 ", None, None, false).is_err());
    }

    /// A Codex that reads keys (no bracketed paste: Windows) gets its header
    /// ended by one space, plain text, not a line break it drops outside a
    /// paste burst, and no key stands in for one: the header shares the
    /// first line. The message's own line breaks stay. Every other harness,
    /// and a Codex that gets a bracketed paste, are unchanged.
    #[test]
    fn a_codex_reading_keys_gets_its_header_ended_by_a_space() {
        use cmux_protocol::Harness;
        let typed = |message: &str, from: Option<&str>, harness, reads_keys| {
            String::from_utf8(keystrokes(message, from, harness, reads_keys).unwrap().0).unwrap()
        };
        // What is typed as keys: the text between the paste's markers.
        let inside = |paste: String| paste.strip_prefix("\x1b[200~").and_then(|p| p.strip_suffix("\x1b[201~")).unwrap().to_string();
        let codex = |message: &str, from: &str| inside(typed(message, Some(from), Some(Harness::Codex), true));

        assert_eq!(codex("one\ntwo", "dev-1"), "[message from dev-1, via mira agent send] one\ntwo");
        assert_eq!(codex("  one\ntwo", "dev-1"), "[message from dev-1, via mira agent send] one\ntwo", "one space, however the message starts");
        // A sender name that carries the header's end past ConPTY's first
        // 4096-byte read, and a message with its own ESC and CR: still text
        // alone, no ESC and no CR anywhere.
        let long = "n".repeat(4053);
        for text in [codex("one\ntwo", "dev-1"), codex("one\ntwo\x1b\r", &long)] {
            assert!(!text.contains('\x1b') && !text.contains('\r'), "{:?}", &text[text.len().saturating_sub(60)..]);
            assert!(text.ends_with(", via mira agent send] one\ntwo"), "{:?}", &text[text.len().saturating_sub(60)..]);
        }

        let header = "\x1b[200~[message from dev-1, via mira agent send]";
        for (harness, reads_keys) in
            [(Some(Harness::Codex), false), (Some(Harness::Claude), true), (Some(Harness::Pi), true), (Some(Harness::OpenCode), true), (None, true)]
        {
            assert_eq!(typed("one\ntwo", Some("dev-1"), harness, reads_keys), format!("{header}\none\ntwo\x1b[201~"), "{harness:?} {reads_keys}");
        }
        assert_eq!(typed("one\ntwo", None, Some(Harness::Codex), true), "\x1b[200~one\ntwo\x1b[201~", "no header");
    }

    #[test]
    fn queues_to_a_codex_thread_the_text_it_would_have_typed() {
        const THREAD: &str = "01a1a33b-9734-7550-86c0-568d0d0fdc39";
        let text = message_text("Tests pass.\tok", Some("dev-1")).unwrap();
        assert_eq!(text, "[message from dev-1, via mira agent send]\nTests pass.  ok");
        let (paste, _) = keystrokes("Tests pass.\tok", Some("dev-1"), None, false).unwrap();
        assert_eq!(paste, [b"\x1b[200~", text.as_bytes(), b"\x1b[201~"].concat());

        let record = format!("codex:{}", THREAD.to_uppercase());
        assert_eq!(
            codex_queue_args(Some(&record), &text).unwrap(),
            ["queue", "--thread", THREAD, "--message=[message from dev-1, via mira agent send]\nTests pass.  ok"]
        );
        // A text that looks like a flag stays the message.
        assert_eq!(codex_queue_args(Some(&record), "--help").unwrap()[3], "--message=--help");
        // No thread to queue on: typed instead.
        for bad in [None, Some("pi:a1"), Some("claude-fg:s"), Some("codex:"), Some("codex:abc; rm -rf ~"), Some("codex:--help")] {
            assert_eq!(codex_queue_args(bad, &text), None, "{bad:?}");
        }
    }

    /// The space after the header is for a Codex reading keys alone:
    /// `message_text` is what `codex queue` gets and what a handed turn is
    /// matched against, and a queued message is never typed as keys, so it
    /// keeps its line break. The two differ in that one character only.
    #[test]
    fn a_codex_reading_keys_is_queued_and_matched_with_the_newline() {
        const THREAD: &str = "01a1a33b-9734-7550-86c0-568d0d0fdc39";
        let text = message_text("one\ntwo", Some("dev-1")).unwrap();
        assert_eq!(text, "[message from dev-1, via mira agent send]\none\ntwo");
        let record = format!("codex:{THREAD}");
        assert_eq!(codex_queue_args(Some(&record), &text).unwrap()[3], format!("--message={text}"));

        let (paste, _) = keystrokes("one\ntwo", Some("dev-1"), Some(cmux_protocol::Harness::Codex), true).unwrap();
        assert_eq!(paste, [b"\x1b[200~", text.replacen('\n', " ", 1).as_bytes(), b"\x1b[201~"].concat());
    }

    #[test]
    fn tells_a_queued_message_from_one_to_type() {
        const THREAD: &str = "01a1a33b-9734-7550-86c0-568d0d0fdc39";
        assert_eq!(queue_outcome(Some(0), &format!("Queued message 4 for thread {THREAD}\n")), Ok(()));
        let none = format!("Error: thread/queue/add failed: no rollout found for thread id {THREAD}\n");
        assert_eq!(queue_outcome(Some(1), &none), Err("Codex has no thread to queue on yet (before its first turn)".into()));
        // An older Codex, which takes `queue` as its prompt or refuses it,
        // and no Codex at all on a remote.
        let older = Err("this Codex has no `codex queue`".to_string());
        assert_eq!(queue_outcome(Some(2), "error: unexpected argument '--thread' found\n\nUsage: codex [OPTIONS] [PROMPT]\n"), older);
        assert_eq!(queue_outcome(Some(2), "error: unrecognized subcommand 'queue'\n"), older);
        assert_eq!(queue_outcome(Some(127), "zsh:1: command not found: codex\n"), older);
        // Anything else failed, saying why.
        assert_eq!(queue_outcome(Some(1), "Error: database is locked\n\n"), Err("codex queue: Error: database is locked (exit 1)".into()));
        assert_eq!(queue_outcome(None, ""), Err("codex queue: a signal".into()));
    }

    #[cfg(unix)]
    #[test]
    fn runs_codex_queue_with_the_panes_environment_and_never_hangs() {
        use std::path::Path;
        use std::time::{Duration, Instant};
        let sh = Path::new("/bin/sh");
        let script = |s: &str| vec!["-c".to_string(), s.to_string()];
        let limit = Duration::from_secs(5);
        let env = [("CODEX_HOME", "/pane/.codex".to_string())];
        assert_eq!(run_codex_queue(sh, &script(r#"[ "$CODEX_HOME" = /pane/.codex ] && echo Queued"#), &env, limit), Ok(()));
        assert_eq!(
            run_codex_queue(sh, &script("echo 'Error: no rollout found for thread id x' >&2; exit 1"), &[], limit),
            Err("Codex has no thread to queue on yet (before its first turn)".into())
        );
        assert_eq!(run_codex_queue(Path::new("/nonexistent/codex"), &[], &[], limit), Err("no /nonexistent/codex to run".into()));
        // One that never answers is killed at the limit.
        let began = Instant::now();
        let hung = run_codex_queue(sh, &script("sleep 10"), &[], Duration::from_millis(200));
        assert!(hung.is_err_and(|e| e.contains("did not answer")));
        assert!(began.elapsed() < Duration::from_secs(5));
        // One that answers and leaves a process holding its output behind
        // (a node wrapper's child, a daemon) is read when it exits.
        let began = Instant::now();
        assert_eq!(run_codex_queue(sh, &script("sleep 10 & echo Queued"), &[], Duration::from_secs(3)), Ok(()));
        assert!(began.elapsed() < Duration::from_secs(3));
        assert_eq!(
            run_codex_queue(sh, &script("sleep 10 & echo 'error: unrecognized subcommand' >&2; exit 2"), &[], limit),
            Err("this Codex has no `codex queue`".into())
        );
    }

    #[test]
    fn matches_each_turn_to_the_message_it_carries() {
        let alpha = message_text("Reply with ALPHA.", Some("planner")).unwrap();
        let beta = message_text("Reply with ALPHAS.", Some("planner")).unwrap();
        let queued = [alpha.clone(), beta.clone()];
        let which = |prompt: &str| queued.iter().position(|m| turn_carries(prompt, m));
        // In either order, each start names its own message.
        assert_eq!(which(&beta), Some(1));
        assert_eq!(which(&alpha), Some(0));
        // Stored with other line endings or a trailing newline: the same.
        assert_eq!(which(&format!("{}\n", alpha.replace('\n', "\r\n"))), Some(0));
        // Not the same text: the header, a word, leading space all count.
        assert_eq!(which("Reply with ALPHA."), None);
        assert_eq!(which(&alpha.replace("planner", "worker")), None);
        assert_eq!(which(&format!(" {alpha}")), None);
    }

    #[test]
    fn a_notify_tells_which_handed_messages_ran() {
        let (alpha, beta) = ("[message from planner, via mira agent send]\nALPHA", "[message from planner, via mira agent send]\nBETA");
        let ins = |ins: &[&str]| ins.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let handed = |texts: &[&str]| {
            let mut h = HandedTurns::default();
            for (id, text) in texts.iter().enumerate() {
                h.hand(id as u64 + 1, text);
            }
            h
        };
        // By content: the second ran first, and a steer added is no message.
        let mut h = handed(&[alpha, beta]);
        assert_eq!(h.end(Some("t1"), Some(&ins(&[beta, "and faster"]))), [2]);
        assert_eq!(h.end(Some("t2"), Some(&ins(&["the person's own"]))), Vec::<u64>::new());
        assert!(h.holds(1) && !h.holds(2));
        // One input takes one message, the oldest of the same text.
        let mut h = handed(&[alpha, alpha]);
        assert_eq!(h.end(Some("t1"), Some(&ins(&[alpha]))), [1]);
        assert_eq!(h.end(Some("t2"), Some(&ins(&[alpha]))), [2]);
        // The turn whose start took the first: its notify takes no other.
        let mut h = handed(&[alpha, alpha]);
        assert_eq!(h.start(alpha, Some("t1")), Some(1));
        assert_eq!(h.end(Some("t1"), Some(&ins(&[alpha]))), [1]);
        assert!(h.holds(2));
        // An older mira tells no inputs and no turn: the oldest ran.
        let mut h = handed(&[alpha, beta]);
        assert_eq!(h.end(None, Some(&[])), [1]);
        assert_eq!(HandedTurns::default().end(None, Some(&[])), Vec::<u64>::new());
    }

    #[test]
    fn a_handed_message_ends_with_its_own_turn_whatever_order_the_reports_come_in() {
        let (alpha, beta) = ("ALPHA", "BETA");
        let ins = |ins: &[&str]| ins.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut h = HandedTurns::default();
        h.hand(1, alpha);
        h.hand(2, beta);
        assert_eq!(h.start(alpha, Some("t1")), Some(1));
        assert_eq!(h.start(beta, Some("t2")), Some(2));
        // Notifies out of order: each ends its own turn's message.
        assert_eq!(h.end(Some("t2"), Some(&ins(&[beta]))), [2]);
        // The rollout's end of the same turn, after: nothing more.
        assert_eq!(h.end(Some("t2"), None), Vec::<u64>::new());
        // The rollout tells only by turn id.
        assert_eq!(h.end(Some("t9"), None), Vec::<u64>::new());
        assert_eq!(h.end(Some("t1"), None), [1]);
        assert!(h.is_empty());

        // A notify before the rollout's start of the same turn: the start,
        // read late, does not take the next message of that text.
        let mut h = HandedTurns::default();
        h.hand(3, alpha);
        h.hand(4, alpha);
        assert_eq!(h.end(Some("t3"), Some(&ins(&[alpha]))), [3]);
        assert_eq!(h.start(alpha, Some("t3")), None);
        assert_eq!(h.start(alpha, Some("t4")), Some(4));
        // Taken back, and dropped with its Codex.
        h.hand(5, beta);
        h.unhand(5);
        assert!(!h.holds(5));
        assert_eq!(h.drop_all(), [4]);
    }

    #[test]
    fn codex_gets_its_enter_after_a_paste_burst_ends() {
        use cmux_protocol::Harness;
        use std::time::Duration;
        // Codex's Enter-suppress window plus Windows' burst idle timeout.
        assert!(enter_delay(Some(Harness::Codex)) > Duration::from_millis(120 + 60));
        for other in [Some(Harness::Claude), Some(Harness::Aider), None] {
            assert_eq!(enter_delay(other), Duration::from_millis(120));
        }
    }

    #[test]
    fn a_screen_that_never_changes_is_no_paste() {
        let mut watch = PasteWatch::new("› ".into());
        assert!((0..5).all(|_| !watch.landed("› ")));
    }

    #[test]
    fn a_changed_screen_lands_on_its_second_read() {
        let mut watch = PasteWatch::new("› ".into());
        assert!(!watch.landed("› [Pasted Content 1059 chars]"), "not on its first");
        assert!(watch.landed("› [Pasted Content 1059 chars]"));
    }

    #[test]
    fn a_screen_still_changing_is_waited_for() {
        let mut watch = PasteWatch::new("› ".into());
        for screen in ["› h", "› he", "› hel", "› hell", "› hello"] {
            assert!(!watch.landed(screen), "{screen}");
        }
    }

    #[test]
    fn a_screen_back_to_where_it_was_has_not_landed() {
        let mut watch = PasteWatch::new("› ".into());
        assert!(!watch.landed("› hello"));
        assert!(!watch.landed("› "));
        assert!(!watch.landed("› "), "still and unchanged is no paste");
    }

    #[test]
    fn a_status_line_ticking_above_the_input_box_is_no_paste() {
        let screen = |secs: u32| format!("• Working ({secs}s • esc to interrupt)\n\n› \n\n  100% context left\n");
        let mut watch = PasteWatch::new(screen(2));
        assert!((3..8).all(|secs| !watch.landed(&screen(secs))));
    }

    #[test]
    fn a_paste_lands_under_a_ticking_status_line() {
        let screen = |secs: u32, input: &str| format!("• Working ({secs}s • esc to interrupt)\n\n› {input}\n");
        let mut watch = PasteWatch::new(screen(2, ""));
        assert!(!watch.landed(&screen(3, "")));
        assert!(!watch.landed(&screen(4, "")));
        assert!(!watch.landed(&screen(5, "[Pasted Content 1700 chars]")), "not on its first");
        assert!(watch.landed(&screen(6, "[Pasted Content 1700 chars]")));
    }

    #[test]
    fn a_paste_waits_longer_the_longer_it_is() {
        use std::time::Duration;
        assert_eq!(paste_wait(0), Duration::from_secs(5));
        assert_eq!(paste_wait(5000), Duration::from_secs(15));
    }

    #[test]
    fn clears_only_a_harness_it_knows() {
        use cmux_protocol::Harness;
        assert_eq!(clear_line(Some(Harness::Claude)), Ok("/clear"));
        assert_eq!(clear_line(Some(Harness::Codex)), Ok("/new"));
        assert_eq!(clear_line(Some(Harness::Pi)), Ok("/new"));
        assert_eq!(clear_line(Some(Harness::OpenCode)), Ok("/new"));
        assert_eq!(clear_line(Some(Harness::Antigravity)), Ok("/clear"));
        let aider = clear_line(Some(Harness::Aider)).unwrap_err();
        assert!(aider.contains("Aider"), "{aider}");
        assert!(clear_line(None).is_err());
    }

    /// The record goes where the new conversation is not learned at once.
    #[test]
    fn a_clear_drops_the_record_of_pi_opencode_and_agy() {
        use cmux_protocol::Harness;
        for h in [Harness::Pi, Harness::OpenCode, Harness::Antigravity] {
            assert!(clear_drops_record(Some(h)), "{h:?}");
        }
        for h in [Some(Harness::Claude), Some(Harness::Codex), None] {
            assert!(!clear_drops_record(h), "{h:?}");
        }
    }

    /// Claude Code after a turn, asking (captured in a pane on this
    /// machine).
    const CLAUDE_DIALOG: &str = "\
⏺ ok

✻ Brewed for 2s · done 5:47 PM

────────────────────────────────────────────────────────────────────────────────
  Teach auto mode about your environment?

  Auto mode works better when it knows your environment. Takes about a
  minute.

  ❯ 1. Yes
";

    /// Claude Code idle: the same turn, then the composer between its
    /// rules. The past message above it, a numbered line itself, is added.
    const CLAUDE_IDLE: &str = "\
❯ 1. say ok

⏺ ok

✻ Brewed for 2s · done 5:47 PM

──────────────────────────────────────────────────────────────────────── lead ─
❯ 
────────────────────────────────────────────────────────────────────────────────
  ? for shortcuts
";

    /// Codex 0.165 signing in (rendered in a PTY with an empty CODEX_HOME):
    /// its cursor is an ASCII `>`.
    const CODEX_LOGIN: &str = "\
  Welcome to Codex, OpenAI's command-line coding agent

  Choose how you want to use Codex.

> 1. Sign in with ChatGPT
     Usage included with Plus, Pro, Business, and Enterprise plans
  2. Sign in with Device Code
     Sign in from another device with a one-time code
  3. Use an OpenAI API key
     Pay for what you use
  4. Use Amazon Bedrock
     Connect using your AWS credentials

  Press enter to continue
";

    /// Codex's update prompt. Reconstructed, not captured: the text is
    /// the strings in the Codex 0.165 binary, laid out as its menus are;
    /// this install only ever showed the banner without a menu.
    const CODEX_UPDATE: &str = "\
  ✨ Update available! 0.165.0 -> 0.166.0

  Release notes: https://github.com/openai/codex/releases/latest

› 1. Update now (runs `npm install -g @openai/codex`)
  2. Skip
  3. Skip until next version

  Press enter to continue
";

    /// Codex asking to run a command. Reconstructed, not captured, from
    /// the same binary's strings.
    const CODEX_APPROVAL: &str = "\
• Running cargo test

  Would you like to run the following command?

  $ cargo test

› 1. Yes, proceed (y)
  2. Yes, and don't ask again for commands that start with `cargo test` (p)
  3. No, and tell Codex what to do differently (esc)

  Press enter to confirm or esc to cancel
";

    /// Codex 0.165 idle, as rendered in a PTY, with a past message and
    /// its answer added above the composer.
    const CODEX_IDLE: &str = "\
╭──────────────────────────────────────────────────────────────╮
│ >_ OpenAI Codex (v0.165.0)                                   │
│                                                              │
│ directory: ~/proj                                            │
╰──────────────────────────────────────────────────────────────╯

› 1. do X

• ok

› Ask Codex to do anything

  ? for shortcuts
";

    /// Codex 0.165 starting with no login, its logo drawn and the menu
    /// below it not yet (rendered in a PTY; what a sandbox caught).
    const CODEX_WELCOME: &str = "\
                        ⣀⣀⣤⣤⣤⣤⣤⣄⣀⣀
                    ⢀⣤⣶⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣶⣦⣀
                  ⣠⣾⣿⣿⣿⣿⠿⠛⠛⠛⠛⠛⠛⠻⢿⣿⣿⣿⣿⣿⣷⣦
                ⣠⣾⣿⣿⣿⠟⠉           ⠙⠻⣿⣿⣿⣿⣷⣄
               ⢠⣿⣿⣿⡿⠁               ⠈⢿⣿⣿⣿⣿⣆
              ⢠⣿⣿⣿⡟⠁  ⢀⣤⣤⣄            ⠹⣿⣿⣿⣿⡄
              ⣾⣿⣿⣿⠁   ⢸⣿⣿⣿⣷⡀           ⢹⣿⣿⣿⣷
             ⢀⣿⣿⣿⡟     ⢻⣿⣿⣿⣷⡄           ⣿⣿⣿⣿⡄
             ⠘⣿⣿⣿⡇      ⣿⣿⣿⣿⣿           ⣿⣿⣿⣿⡇
              ⣿⣿⣿⣷     ⣼⣿⣿⣿⡿⠃ ⢀⣀⣀⣀⣀⣀⣀⡀  ⣿⣿⣿⣿⡇
              ⢽⣿⣿⣿⡆   ⢸⣿⣿⣿⡿⠁ ⢸⣿⣿⣿⣿⣿⣿⣿⣿⡆⢀⣿⣿⣿⣿⠃
              ⠘⢿⣿⣿⣿⡄   ⠉⠛⠋    ⠉⠛⠛⠛⠛⠛⠛⠛⠁⣸⣿⣿⣿⡿
               ⠘⣿⣿⣿⣿⣆                ⢀⣼⣿⣿⣿⣿⠃
                ⠘⢿⣿⣿⣿⣷⣄            ⢀⣤⣾⣿⣿⣿⡿⠃
                  ⠙⢿⣿⣿⣿⣿⣶⣤⣀⣀   ⣀⣀⣤⣶⣿⣿⣿⣿⣿⠟⠁
                    ⠉⠛⠿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⡿⠛⠁
                        ⠉⠛⠻⠿⠿⠿⠿⠿⠿⠟⠛⠋⠁
";

    /// Codex 0.165 starting logged in (rendered in a PTY): its input box
    /// is up already, under a header whose `>_` is no glyph.
    const CODEX_LOADING: &str = "\
  >_ OpenAI Codex (v0.165.0)
     loading



                                             ⣀⣤⣤⣤⣀⣀
                                          ⣠⣶⣿⣿⣿⣿⣿⣿⣿⣿⣦⣤⣤⣤⣤⣤⣤⡀
                                        ⢀⣾⣿⣿⠿⠋⠉⠉⢉⣭⣿⣿⣿⣿⣿⠿⣿⣿⣿⣿⣷⣄
                                       ⣀⣾⣿⣿⠃ ⣀⣴⣾⣿⣿⡿⠟⠋ ⣀⡀ ⠈⠙⢿⣿⣿⣧
                                    ⣀⣶⣿⣿⣿⣿⡇ ⢸⣿⣿⡿⠛⠉⢀⣠⣴⣿⣿⣿⣷⣦⣀⠈⢻⣿⣿⡇
                                   ⣰⣿⣿⡿⢿⣿⣿⡇ ⢸⣿⣿⢀⣤⣶⣿⣿⣿⠟⠛⠻⣿⣿⣿⣿⣮⣿⣿⡷
                                  ⢰⣿⣿⡟⠁⢸⣿⣿⡇ ⢸⣿⣿⣿⣿⠿⠿⣿⣿⣿⣦⣄⡀⠈⠛⠿⣿⣿⣿⣧⡀
                                  ⣾⣿⣿⠃ ⢸⣿⣿⡇ ⢸⣿⣿⠋⠁  ⠈⠙⢻⣿⣿⣿⣶⣤⡀ ⠹⢿⣿⣷⡄
                                  ⢸⣿⣿⣇ ⠸⣿⣿⣷⣦⣼⣿⣿      ⢸⣿⣿⠻⢿⣿⣿⡇ ⠘⣿⣿⣿
                                  ⠈⢿⣿⣿⣦⡀⠈⠛⠿⣿⣿⣿⣿⣄⡀  ⢀⣠⣼⣿⣿  ⣿⣿⡇  ⣿⣿⣿⠇
                                    ⢻⣿⣿⣿⣷⣦⣀⠈⠙⠻⣿⣿⣿⣶⣶⣿⣿⣿⣿⣿  ⣿⣿⡇ ⣠⣿⣿⣿
                                    ⢸⣿⣿⡿⢿⣿⣿⣿⣦⣠⣴⣿⣿⣿⡿⠟⠋⢸⣿⣿  ⣿⣿⣷⣴⣿⣿⣿⠃
                                    ⠘⣿⣿⣷ ⠈⠛⢿⣿⣿⣿⠿⠋⠉ ⣠⣴⣿⣿⣿  ⣿⣿⣿⣿⣿⠟⠁
                                     ⠻⣿⣿⣿⣤⣀ ⠈⠉ ⢀⣤⣶⣿⣿⣿⠿⠟⠁ ⣰⣿⣿⡟⠋⠁
                                      ⠈⠿⣿⣿⣿⣿⣶⣾⣿⣿⣿⣿⠟⠋⠁  ⣠⣼⣿⣿⡟
                                         ⠙⠛⠛⠛⠻⠛⢿⣿⣿⣿⣿⣷⣾⣿⣿⣿⡿⠏
                                                ⠈⠙⠛⠿⠿⠿⠿⠛⠉



› Ask Codex to do anything


  ? for shortcuts
";

    /// Codex 0.165 idle after a turn: our team's real reviewer, its screen
    /// read through `mira read-screen` (the bottom of it).
    const CODEX_AFTER_A_TURN: &str = "\
• Explored · 1 failed
  └ Search read-screen-request|readScreen|
           serialize.*buffer|serialize\\( in src
    Read registry.ts
    + Show details

• The readiness checks run without holding app
  locks, but the advertised 10-second bound needs a
  closer look: each screen read can itself wait up
  to five seconds. I’m checking whether the retry
  loop can exceed that bound before I finalize.

• Explored
  └ Read server.rs, handoff.rs
    + Show details

• Ran /Applications/Mirador.app/Contents/MacOS/mir…
  └ e1ea323e-8fc7-409c-9bac-facfebc8bf64
    + Show details

• CHANGES sent to the planner: slow screen reads
  can push the refusal past the stated 10-second
  bound, and the Codex-while-working case still
  needs coverage.

  Worked for 50s • 12:53


› Ask Codex to do anything
";

    /// Codex 0.165 mid-turn: our team's real reviewer while it reviewed a
    /// commit, its screen read through `mira read-screen` by the planner
    /// (the last 20 lines). The input box stays up under "• Working".
    const CODEX_WORKING: &str = "\
  box screen was seen, a read cut short refuses
  rather than types; the welcome e2e asserts the
  refusal arrives in [10 s, 12 s). New REAL
  fixtures: Codex after a turn (your own pane),
  Claude while working (the planner's pane mid-
  turn). A Codex-mid-turn capture is being taken
  from your pane while you review this, and will
  be added as a fixture. APPROVE or CHANGES via
  mira agent send planner.


• I’ll inspect the timeout changes and the new
  real-screen fixtures, including whether an
  interrupted read after seeing a no-input state
  refuses safely.

• Working (2s • esc to interrupt)


› Ask Codex to do anything
";

    /// Codex 0.173 thirty seconds into a turn, a tip drawn under its status
    /// line: the bottom of a real screen, read by the local-model test on
    /// a CI runner.
    const CODEX_WORKING_WITH_A_TIP: &str = "\
  ipsum dolor lorem ipsum dolor lorem ipsum dolor


• Working (30s • esc to interrupt)
  └ Tip: Press ⌃t to open the full transcript.


› Ask Codex to do anything

  qwen default · /private/var/folders/9d/
  l02zfgrs7c16twd3wbpdmhkc0000gn/T/me2e-8039-
  lmcodexwork/home/proj · Reply with the word…
  ← for agents            ⚠ 1 warning · f2 to view
";

    /// Claude Code mid-turn, a tool running: our team's real planner, its
    /// screen read through `mira read-screen` (the bottom of it). The input
    /// box stays up while it works.
    const CLAUDE_WORKING: &str = "\
⏺ I'm flagging two issues for the worker: the 10-second wait can stretch to nearly 15 seconds since
  each screen read takes up to 5 seconds and the deadline check happens after the read, and there's no
  test screen for Codex mid-turn, which risks wrongly blocking a send that would otherwise work.

  Sending the reviewer's two changes to the worker · 29s
  ⎿  $ /Applications/Mirador.app/Contents/MacOS/mira agent send worker --wait --timeout 590 \"Reviewer
     CHANGES on ad2b281 (step 3), two things:
     1) The 10 s bound isn't one: screen_refusal checks the deadline only after each read_screen,
     which can itself block up to 5 s, so a read started just before 10 s… (27s)
     (ctrl+b to run in background)

✳ Fluttering… (1m 53s · ↓ 3.7k tokens)
                                                              ✔ Update installed · /restart to apply
──────────────────────────────────────────────────────────────────────────────────────────── planner ─
❯
";

    // agy 1.5.24, run in a PTY 120 columns wide (a trusted folder, its
    // account's address replaced); blank rows dropped.
    const AGY_IDLE: &str = "\
      ▄▀▀▄        Antigravity CLI 1.5.24
     ▀▀▀▀▀▀       me@example.com (Antigravity Starter Quota)
    ▀▀▀▀▀▀▀▀      Gemini 4 Hydrogen (High)
   ▄▀▀    ▀▀▄     ~/Workspace
  ▄▀▀      ▀▀▄
 ┃ Auto is now the default agent mode
 ┃ Press Shift+Tab to switch agent modes, or change Agent Mode in /config.
 ┃ esc to dismiss
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
> Auto mode: edits & safe commands auto-approved (shift+tab to cycle)
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
? for shortcuts                                                                          auto · Gemini 4 Hydrogen · high
";

    /// Its first turn at work: the box stays up, a spinner above it. The
    /// short rule is the top of its first message's box.
    const AGY_WORKING: &str = "\
  ▄▀▀      ▀▀▄
────────────────────────────────────────────────────────────
> clear
○ Thought for 2.4s (Initial interpretation leans toward a CLI command invocation, yet ambiguity surrounds whether t...)
● Explored 1 file (SKILL.md) (ctrl+o to expand)
⡿  Reading file...
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
>
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
esc to cancel                                                                            auto · Gemini 4 Hydrogen · high
";

    /// `/` typed: the commands, under the box.
    const AGY_TYPING_A_COMMAND: &str = "\
 ┃ esc to dismiss
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
> /
────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
> /add-dir             Add a directory to the workspace
  /agents              List available custom agents
  /artifact            View and review artifacts
  /btw                 Ask a side question without interrupting the current task
  /changelog           Show release notes and changes
   ↓ 45 more
  ↑/↓ Navigate · enter Select · tab Complete
esc to cancel                                                                            auto · Gemini 4 Hydrogen · high
";

    /// Started in a folder it does not trust yet, on the alternate screen.
    const AGY_TRUST: &str = "\
Accessing workspace:
/Users/me/Workspace/probe
Do you trust the contents of this project?
Antigravity CLI requires permission to read, edit, and execute files here.
> Yes, I trust this folder
  No, exit
  ↑/↓ Navigate · enter Confirm
                                                                                         auto · Gemini 4 Hydrogen · high
";

    #[test]
    fn sees_agy_as_it_draws() {
        use cmux_protocol::Harness::Antigravity;
        use Showing::{Choice, Composer, Neither};
        assert_eq!(showing_in(AGY_IDLE, Some(Antigravity)), Composer);
        assert_eq!(showing_in(AGY_WORKING, Some(Antigravity)), Composer);
        // Something under the box: not the box, a draft's commands included.
        assert_eq!(showing_in(AGY_TYPING_A_COMMAND, Some(Antigravity)), Neither);
        let (above, footer) = AGY_IDLE.trim_end().rsplit_once('\n').unwrap();
        let asking = format!("{above}\n Allow command: npm test?\n   Allow\n   Deny\n{footer}\n");
        assert_eq!(showing_in(&asking, Some(Antigravity)), Neither);
        assert_eq!(showing_in(above, Some(Antigravity)), Neither, "no footer yet");
        assert_eq!(showing_in(AGY_TRUST, Some(Antigravity)), Choice("> Yes, I trust this folder"));
        // After `/clear`: the header, an empty box.
        let rule = "─".repeat(120);
        let cleared = format!("  ▄▀▀      ▀▀▄\n{rule}\n>\n{rule}\n? for shortcuts   auto · Gemini 4 Hydrogen · high\n");
        assert_eq!(showing_in(&cleared, Some(Antigravity)), Composer);
        // Its logo before the box is drawn; a rule alone.
        let header: String = AGY_IDLE.lines().take(5).map(|l| format!("{l}\n")).collect();
        assert_eq!(showing_in(&header, Some(Antigravity)), Neither);
        assert_eq!(showing_in(&format!("{rule}\n"), Some(Antigravity)), Neither);
    }

    // Pi 1.3.0 and OpenCode 2.0.31, each driven in a PTY 110 columns wide
    // with a local model; blank runs and the directory shortened.
    const PI_IDLE: &str = "\
 I've received your request. Please provide the actual command or instruction you'd like me to process.
──────────────────────────────────────────────────────────────────────────────────────────────────────────────

──────────────────────────────────────────────────────────────────────────────────────────────────────────────
~/work/app
↑1.7k ↓223 1.5%/128k (auto)                                                                               qwen
";

    // Opened on its first row, not `"\`: a continued line loses its
    // leading space, and Pi's message starts a column in from its rule.
    const PI_WORKING: &str = " [message from planner, via mira agent send]
 Reply with only the word PELICAN.
 Second line: ignore it.
── ⠹ Working ─────────────────────────────────────────────────────────────────────────────────────────────────

──────────────────────────────────────────────────────────────────────────────────────────────────────────────
~/work/app
1.2%/128k (auto)                                                                                          qwen
";

    /// Pi with `/new` typed: the commands it matches listed under the box.
    const PI_TYPING_A_COMMAND: &str = "\
 Error: 500: {\"message\":\"recorder\"}
── ⠇ Retrying (2/3) in 2s... (escape to cancel) ──────────────────────────────────────────────────────────────
/new
──────────────────────────────────────────────────────────────────────────────────────────────────────────────
→ new         Start a new session
~/work/app
1.2%/128k (auto)                                                                                (rec) recmodel
";

    const PI_TRUST: &str = "\
 Pi can explain its own features and look up its docs. Ask it how to use or extend Pi.
──────────────────────────────────────────────────────────────────────────────────────────────────────────────

 Trust project folder?
 ~/work/app

 This allows pi to load .pi settings and resources, install missing project packages, and execute project
 extensions.

 → Trust
   Trust parent folder
 (~/work)
   Trust (this session only)
   Do not trust
   Do not trust (this session only)

 ↑↓ navigate  enter select  escape/ctrl+c cancel

──────────────────────────────────────────────────────────────────────────────────────────────────────────────
";

    const OPENCODE_IDLE: &str = "\
                                           /update to install v2.3.2

                  ┃
                  ┃  Ask anything… \"Fix broken tests\"
                  ┃
                  ┃  Build · Qwen Local
                  ╹▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀
                  ~/work/app  shift+tab agents  ctrl+p commands
";

    const OPENCODE_WORKING: &str = "\
 ⠧ New session                   +
  ┃
  ┃  [message from planner, via mira agent send]
  ┃  Reply with only the word PELICAN.
  ┃  Second line: ignore it.
  ┃
  ┃  Build · Qwen Local
  ╹▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀
   ⬝⬝⬝⬝⬝⬝⬝⬝ esc interrupt                                                  shift+tab agents  ctrl+p commands
";

    const OPENCODE_PERMISSION: &str = "\
  ┃
  ┃  Use your bash tool to run the command: ls
  ┃

     + Thought · 1.4s

  ┃
  ┃  ⠼ ls
  ┃

  ┃
  ┃  △ Permission required
  ┃
  ┃  $ ls
  ┃
  ┃
  ┃   Allow once   Always allow   Reject                       ctrl+f fullscreen  ⇆ select  enter confirm
  ┃
";

    // Dialogs over or in place of the box, captured by the step's reviewer
    // on the same versions, trimmed the same way.
    const PI_RESUME: &str = "\
──────────────────────────────────────────────────────────────────────────────────────────────────────────────
Resume Session (Current Folder)                            ◉ Current Folder | ○ All  Name: All  Sort: Threaded
tab scope · re:<pattern> regex · \"phrase\" exact
ctrl+s sort · ctrl+n named · ctrl+d delete · ctrl+p path (off) · ctrl+r rename
>
› dev                                                                                                    3 43m
──────────────────────────────────────────────────────────────────────────────────────────────────────────────
~/work/app
0.0%/128k (auto)                                                                                          qwen
";

    const OPENCODE_PALETTE: &str = "\
                             Commands                                         esc
                             Search
                             Suggested
                             Switch session                              ctrl+x l
                             Switch model                                ctrl+x m
                             Connect an integration
                             Open settings
                  ┃
                  ┃  Ask     Session
                  ┃          Switch session                              ctrl+x l
                  ┃  Dev     New session                                 ctrl+x n
                  ╹▀▀▀▀▀▀    Clear session                                           ▀▀▀▀▀▀▀▀
";

    const OPENCODE_MODELS: &str = "\
                             Select model                                     esc
                             Search
                             Tidepool Alpha Free                             Free
                  ┃  Dev     Beam Free                                       Free
                  ╹▀▀▀▀▀▀    MiMo-V2.6-Flash Free                            Free    ▀▀▀▀▀▀▀▀
";

    const OPENCODE_SESSIONS: &str = "\
               Sessions for proj                                                            esc
               Search
               Today
               New session - 2026-11-19T13:40:41.609Z
               delete ctrl+d  rename ctrl+r                                 all projects ctrl+a
                  ┃
                  ┃  Ask anything… \"Fix a TODO in the codebase\"
                  ┃
                  ┃  Dev · qwen Local
                  ╹▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀
";

    const OPENCODE_THEMES: &str = "\
                             Themes                                           esc
                             Search
                  ┃
                  ┃  Dev · qwen Local
                  ╹▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀
";

    /// Pi and OpenCode, by what each draws: the input box, idle or
    /// working, is somewhere to type; Pi's trust question and OpenCode's
    /// permission are menus a message would answer; neither's banner or
    /// a shell is either.
    #[test]
    fn sees_pi_and_opencode_as_they_draw() {
        use cmux_protocol::Harness::{OpenCode, Pi};
        use Showing::{Choice, Composer, Neither};
        assert_eq!(showing_in(PI_IDLE, Some(Pi)), Composer);
        assert_eq!(showing_in(PI_WORKING, Some(Pi)), Composer);
        assert_eq!(showing_in(PI_TYPING_A_COMMAND, Some(Pi)), Composer);
        assert_eq!(showing_in(PI_TRUST, Some(Pi)), Choice("→ Trust"));
        assert_eq!(
            showing_in(PI_RESUME, Some(Pi)),
            Choice("› dev                                                                                                    3 43m")
        );
        assert_eq!(showing_in(OPENCODE_IDLE, Some(OpenCode)), Composer);
        assert_eq!(showing_in(OPENCODE_WORKING, Some(OpenCode)), Composer);
        assert_eq!(
            showing_in(OPENCODE_PERMISSION, Some(OpenCode)),
            Choice("┃   Allow once   Always allow   Reject                       ctrl+f fullscreen  ⇆ select  enter confirm")
        );
        // Its dialogs, though the box still shows behind them.
        for (screen, title) in [
            (OPENCODE_PALETTE, "Commands"),
            (OPENCODE_MODELS, "Select model"),
            (OPENCODE_SESSIONS, "Sessions for proj"),
            (OPENCODE_THEMES, "Themes"),
        ] {
            let Choice(row) = showing_in(screen, Some(OpenCode)) else { panic!("{title}: not a choice") };
            assert!(row.starts_with(title) && row.ends_with(" esc"), "{row}");
        }
        // OpenCode's banner before its box is drawn; Pi's header alone.
        let banner: String = OPENCODE_IDLE.lines().take(2).map(|l| format!("{l}\n")).collect();
        assert_eq!(showing_in(&banner, Some(OpenCode)), Neither);
        assert_eq!(showing_in(" ▀▀█  v1.3.0\n █▀ █ escape interrupt\n", Some(Pi)), Neither);
        let shell = "yoanmarti@mac app % pi\n";
        assert_eq!((showing_in(shell, Some(Pi)), showing_in(shell, Some(OpenCode))), (Neither, Neither));
        // Their screens are not judged by another's glyphs, nor theirs
        // by Claude Code's: `→ Trust` is no Claude Code menu.
        assert_eq!(showing_in(CLAUDE_DIALOG, Some(cmux_protocol::Harness::Claude)), Choice("❯ 1. Yes"));
        assert_eq!(showing(PI_TRUST), Neither);
    }

    #[test]
    fn sees_a_menu_the_agent_is_showing() {
        use Showing::Choice;
        assert_eq!(showing(CLAUDE_DIALOG), Choice("❯ 1. Yes"));
        assert_eq!(showing(CODEX_LOGIN), Choice("> 1. Sign in with ChatGPT"));
        assert_eq!(showing(CODEX_UPDATE), Choice("› 1. Update now (runs `npm install -g @openai/codex`)"));
        assert_eq!(showing(CODEX_APPROVAL), Choice("› 1. Yes, proceed (y)"));
        // Moved down, the cursor is still the one selection.
        let second = CODEX_UPDATE.replace("› 1. Update", "  1. Update").replace("  2. Skip\n", "› 2. Skip\n");
        assert_eq!(showing(&second), Choice("› 2. Skip"));
    }

    #[test]
    fn sees_the_input_box_however_it_reads() {
        use Showing::Composer;
        assert_eq!(showing(CLAUDE_IDLE), Composer);
        assert_eq!(showing(&CLAUDE_IDLE.replace("❯ \n", "❯ fix the bug\n")), Composer);
        assert_eq!(showing(CODEX_IDLE), Composer);
        assert_eq!(showing(&CODEX_IDLE.replace("› Ask Codex to do anything", "› fix the bug")), Composer);
        assert_eq!(showing(CODEX_LOADING), Composer);
        assert_eq!(showing(CODEX_AFTER_A_TURN), Composer);
        assert_eq!(showing(CODEX_WORKING), Composer);
        assert_eq!(showing(CLAUDE_WORKING), Composer);
        // A number that is not a menu row's.
        assert_eq!(showing("› 2026 was a year\n"), Composer);
        assert_eq!(showing("› 1.5 seconds\n"), Composer);
    }

    /// Claude Code's input box, fresh: its placeholder after the glyph
    /// (as read-screen reads it: the dim text is text). The glyph is on
    /// row 1.
    const CLAUDE_FRESH: &str = "\
────────────────────────────────────────────────────────────────────────────────
❯ Try \"how does styles.css work?\"
────────────────────────────────────────────────────────────────────────────────
  ? for shortcuts
";

    #[test]
    fn sees_a_draft_by_where_the_cursor_is() {
        use cmux_protocol::Harness::{Claude, Codex};
        // Empty, placeholder or not: the cursor sits after `❯ `.
        assert!(!has_draft(CLAUDE_FRESH, (1, 2), "", Some(Claude)));
        assert!(!has_draft(CLAUDE_IDLE, (7, 2), "", Some(Claude)));
        // `pa` typed: the cursor moved past it.
        let typed = CLAUDE_IDLE.replace("❯ \n", "❯ pa\n");
        assert!(has_draft(&typed, (7, 4), "", Some(Claude)));
        // A draft of two lines: the cursor is on the line below the glyph.
        let two = CLAUDE_IDLE.replace("❯ \n", "❯ no, wait\n  and also\n");
        assert!(has_draft(&two, (8, 10), "", Some(Claude)));
        // Codex's placeholder, its glyph on row 10, and a draft there.
        assert!(!has_draft(CODEX_IDLE, (10, 2), "", Some(Codex)));
        let typed = CODEX_IDLE.replace("› Ask Codex to do anything", "› pause");
        assert!(has_draft(&typed, (10, 7), "", Some(Codex)));
    }

    #[test]
    fn sees_a_draft_with_the_cursor_moved_to_its_start() {
        use cmux_protocol::Harness::{Claude, Codex, Pi};
        // The cursor after the glyph, only the dim placeholder after it,
        // blanked: empty.
        assert!(!has_draft(CLAUDE_FRESH, (1, 2), "                              ", Some(Claude)));
        assert!(!has_draft(CODEX_IDLE, (10, 2), "                        ", Some(Codex)));
        // `pa` typed, then Home: the cursor is back after the glyph, but
        // what follows it is drawn at normal intensity.
        let typed = CLAUDE_IDLE.replace("❯ \n", "❯ pa\n");
        assert!(has_draft(&typed, (7, 2), "pa", Some(Claude)));
        let typed = CODEX_IDLE.replace("› Ask Codex to do anything", "› pa");
        assert!(has_draft(&typed, (10, 2), "pa   ", Some(Codex)));
        // Not a box: what follows the cursor does not make a draft.
        assert!(!has_draft(PI_IDLE, (0, 40), "pa", Some(Pi)));
    }

    #[test]
    fn finds_the_cursor_after_an_indented_glyph() {
        use cmux_protocol::Harness::Codex;
        let screen = "• ok\n\n  › Ask Codex to do anything\n";
        assert!(!has_draft(screen, (2, 4), "", Some(Codex)));
        assert!(has_draft(screen, (2, 2), "", Some(Codex)));
    }

    #[test]
    fn tells_typing_from_what_the_terminal_reports() {
        for typed in ["a", "pa", "\r", "\x7f", "\x1b[A", "\x1b[1;5C", "\x1b[3~", "\x1bOP", "\x1b", "\x1bb", "\x1b[200~hi\x1b[201~"] {
            assert!(is_typing(typed), "{typed:?} is typing");
        }
        for report in [
            "",
            "\x1b[I",
            "\x1b[O",
            "\x1b[<0;10;5M",
            "\x1b[<0;10;5m",
            "\x1b[M !!",
            "\x1b[5;1R",
            "\x1b[?1;2c",
            "\x1b[>0;276;0c",
            "\x1b[?2004;1$y",
            "\x1b[8;24;80t",
            "\x1b[0n",
            "\x1b]11;rgb:0000/0000/0000\x07",
            "\x1b]10;rgb:ffff/ffff/ffff\x1b\\",
            "\x1bP1$r0m\x1b\\",
        ] {
            assert!(!is_typing(report), "{report:?} is no typing");
        }
        // Coalesced: a focus report and a key in one write is typing; two
        // reports are not.
        assert!(is_typing("\x1b[Ix"));
        assert!(!is_typing("\x1b[I\x1b[<35;3;4M"));
        // Cut short, it may be anything: typing.
        assert!(is_typing("\x1b[<0;10"));
        assert!(is_typing("\x1b]11;rgb"));
    }

    #[test]
    fn queues_behind_a_person_or_another_message() {
        assert_eq!(queue_reason(false, false, false, false, 0), None);
        assert_eq!(
            queue_reason(true, true, true, false, 0).as_deref(),
            Some("the person has a draft in its pane; it goes in once that is sent or cleared")
        );
        assert_eq!(
            queue_reason(false, true, true, false, 2).as_deref(),
            Some("the person is typing in its pane; it goes in once they stop and its input box is empty; 2 messages are ahead of it")
        );
        assert_eq!(queue_reason(false, false, false, false, 1).as_deref(), Some("1 message is ahead of it"));
        // At work, no one in the way: its turn.
        assert_eq!(queue_reason(false, false, true, false, 0).as_deref(), Some("it is at work; it goes in once its turn ends"));
        assert_eq!(
            queue_reason(false, false, true, false, 1).as_deref(),
            Some("it is at work; it goes in once its turn ends; 1 message is ahead of it")
        );
        assert_eq!(person_busy(false, false), None);
        assert_eq!(person_busy(false, true), Some("the person is typing in its pane"));
    }

    #[test]
    fn a_message_sent_now_is_held_by_the_person_and_the_queue_not_the_turn() {
        assert_eq!(queue_reason(false, false, true, true, 0), None);
        assert_eq!(queue_reason(false, false, true, true, 1).as_deref(), Some("1 message is ahead of it"));
        assert_eq!(
            queue_reason(true, false, true, true, 0).as_deref(),
            Some("the person has a draft in its pane; it goes in once that is sent or cleared")
        );
        assert_eq!(
            queue_reason(false, true, true, true, 0).as_deref(),
            Some("the person is typing in its pane; it goes in once they stop and its input box is empty")
        );
    }

    #[test]
    fn sends_now_with_claude_codes_own_chord() {
        let ctrl_x_ctrl_s = Ok(vec![0x18, 0x13]);
        assert_eq!(send_now_keys(None), ctrl_x_ctrl_s);
        assert_eq!(send_now_keys(Some(r#"{"bindings":[]}"#)), ctrl_x_ctrl_s);
        // Claude Code ignores a file it cannot read, for its defaults.
        assert_eq!(send_now_keys(Some("{ not json")), ctrl_x_ctrl_s);
        assert_eq!(send_now_keys(Some(r#"{"bindings":{"Chat":{}}}"#)), ctrl_x_ctrl_s);
        // Only Chat binds the message box's keys.
        let elsewhere = r#"{"bindings":[{"context":"Global","bindings":{"ctrl+x ctrl+s":null,"ctrl+k":"chat:sendNow"}}]}"#;
        assert_eq!(send_now_keys(Some(elsewhere)), ctrl_x_ctrl_s);
        // ctrl+enter alone is no key a terminal types; the default still works.
        let enter = r#"{"bindings":[{"context":"Chat","bindings":{"ctrl+enter":"chat:sendNow"}}]}"#;
        assert_eq!(send_now_keys(Some(enter)), ctrl_x_ctrl_s);
    }

    #[test]
    fn sends_now_with_the_persons_own_chord() {
        let rebound = r#"{"bindings":[{"context":"Chat","bindings":{
            "ctrl+x ctrl+s":null, "ctrl+enter":"chat:sendNow", "meta+s":"chat:sendNow", "Control+K Ctrl+N":"chat:sendNow"}}]}"#;
        assert_eq!(send_now_keys(Some(rebound)), Ok(vec![0x0b, 0x0e]));
        // A key Claude Code refuses to bind, Enter's ctrl+m, is passed over.
        let refused = r#"{"bindings":[{"context":"Chat","bindings":{"ctrl+m":"chat:sendNow","ctrl+y":"chat:sendNow"}}]}"#;
        assert_eq!(send_now_keys(Some(refused)), Ok(vec![0x19]));
    }

    #[test]
    fn says_what_to_bind_when_the_default_send_now_is_gone() {
        for unbound in [
            r#"{"bindings":[{"context":"Chat","bindings":{"ctrl+x ctrl+s":null}}]}"#,
            r#"{"bindings":[{"context":"Chat","bindings":{"ctrl+x  ctrl+s":"chat:stash","ctrl+enter":"chat:sendNow"}}]}"#,
            // A later block's binding replaces an earlier one's.
            r#"{"bindings":[{"context":"Chat","bindings":{"ctrl+k":"chat:sendNow","ctrl+x ctrl+s":null}},
                            {"context":"Chat","bindings":{"ctrl+k":null}}]}"#,
        ] {
            let err = send_now_keys(Some(unbound)).unwrap_err();
            assert!(err.contains("\"chat:sendNow\" in the Chat context of ~/.claude/keybindings.json"), "{err}");
        }
    }

    #[test]
    fn sees_codex_at_work_by_its_status_line() {
        use cmux_protocol::Harness::{Claude, Codex};
        assert!(at_work_on_screen(CODEX_WORKING, Some(Codex)));
        assert!(at_work_on_screen(CODEX_WORKING_WITH_A_TIP, Some(Codex)), "a tip under its status line");
        // A narrower pane: the tip wraps, its second line no `└` of its own.
        let wrapped = CODEX_WORKING_WITH_A_TIP
            .replace("  └ Tip: Press ⌃t to open the full transcript.", "  └ Tip: Press ⌃t to open the full\n    transcript.");
        assert!(at_work_on_screen(&wrapped, Some(Codex)), "a wrapped tip");
        // Narrower still: the status line wraps inside its parenthesis.
        let split = CODEX_WORKING_WITH_A_TIP.replace("• Working (30s • esc to interrupt)", "• Working (30s • esc to\n  interrupt)");
        assert!(at_work_on_screen(&split, Some(Codex)), "a wrapped status line");
        // Flush under a line of transcript, no blank line between.
        let flush = CODEX_WORKING_WITH_A_TIP.replace("dolor\n\n\n• Working", "dolor\n• Working");
        assert_ne!(flush, CODEX_WORKING_WITH_A_TIP);
        assert!(at_work_on_screen(&flush, Some(Codex)), "flush under the transcript");
        // A bullet drawn under the status line.
        let under = CODEX_WORKING.replace("• Working (2s • esc to interrupt)", "• Working (2s • esc to interrupt)\n• Ran ls");
        assert!(at_work_on_screen(&under, Some(Codex)), "a bullet under it");
        // An answer's last bullet wrapping onto the same words: no parenthesis.
        let prose = CODEX_IDLE.replace("• ok", "• Press esc to\n  interrupt) it.");
        assert!(!at_work_on_screen(&prose, Some(Codex)));
        // A command's output under its bullet is no status line.
        let ran = CODEX_IDLE.replace("• ok", "• Ran ls\n  └ esc to interrupt)");
        assert!(!at_work_on_screen(&ran, Some(Codex)));
        // Its turn over, or never begun: the box alone.
        assert!(!at_work_on_screen(CODEX_AFTER_A_TURN, Some(Codex)));
        assert!(!at_work_on_screen(CODEX_IDLE, Some(Codex)));
        // At work with the person's text in its box, which reads the same.
        let typed = CODEX_WORKING.replace("› Ask Codex to do anything", "› pause");
        assert!(at_work_on_screen(&typed, Some(Codex)));
        // The words quoted higher up, in what it said: not its status line.
        let quoted = CODEX_IDLE.replace("• ok", "• Working (2s • esc to interrupt)\n\n• ok");
        assert!(!at_work_on_screen(&quoted, Some(Codex)));
        // An answer whose last bullet names the key: its turn is over.
        let answer = CODEX_IDLE.replace("• ok", "• Press esc to interrupt it.");
        assert!(!at_work_on_screen(&answer, Some(Codex)));
        // Codex only: Claude Code's hooks say when it works.
        assert!(!at_work_on_screen(CLAUDE_WORKING, Some(Claude)));
        assert!(!at_work_on_screen(CODEX_WORKING, Some(Claude)));
        assert!(!at_work_on_screen(CODEX_WORKING, None));
    }

    #[test]
    fn keys_pass_through_a_pane_not_held() {
        let mut hold = KeyHold::default();
        assert!(!hold.keep("p1", b"a"));
        hold.hold("p2");
        assert!(!hold.keep("p1", b"b"));
        assert_eq!(hold.release("p1"), b"");
    }

    #[test]
    fn held_keys_come_back_in_order_once_released() {
        let mut hold = KeyHold::default();
        hold.hold("p1");
        assert!(hold.keep("p1", b"pa"));
        assert!(hold.keep("p1", b"u"));
        assert_eq!(hold.release("p1"), b"pau");
        // Released, the pane takes keys again, and nothing is left.
        assert!(!hold.keep("p1", b"x"));
        assert_eq!(hold.release("p1"), b"");
    }

    #[test]
    fn a_nested_hold_keeps_keys_until_the_last_ends() {
        let mut hold = KeyHold::default();
        hold.hold("p1");
        hold.hold("p1");
        assert!(hold.keep("p1", b"a"));
        assert_eq!(hold.release("p1"), b"");
        assert!(hold.keep("p1", b"b"));
        assert_eq!(hold.release("p1"), b"ab");
    }

    #[test]
    fn sees_no_draft_where_it_cannot_judge() {
        use cmux_protocol::Harness::{Claude, Codex, OpenCode, Pi};
        // A menu is no input box, wherever the cursor is.
        assert!(!has_draft(CLAUDE_DIALOG, (11, 9), "", Some(Claude)));
        assert!(!has_draft(CODEX_APPROVAL, (0, 0), "", Some(Codex)));
        // Nor a screen with neither.
        assert!(!has_draft(CODEX_WELCOME, (0, 5), "", Some(Codex)));
        // Pi and OpenCode draw no glyph to place the cursor against.
        assert!(!has_draft(PI_IDLE, (0, 40), "", Some(Pi)));
        assert!(!has_draft(OPENCODE_IDLE, (0, 40), "", Some(OpenCode)));
        // Nor a harness that is not known.
        let typed = CLAUDE_IDLE.replace("❯ \n", "❯ pa\n");
        assert!(!has_draft(&typed, (7, 4), "", None));
    }

    #[test]
    fn sees_neither_on_a_screen_with_no_glyph() {
        use Showing::Neither;
        assert_eq!(showing(CODEX_WELCOME), Neither);
        assert_eq!(showing(""), Neither);
        // Its loading header alone, its input box not drawn: `>_` is no glyph.
        let header: String = CODEX_LOADING.lines().take(2).map(|l| format!("{l}\n")).collect();
        assert!(header.contains(">_ OpenAI Codex"), "{header}");
        assert_eq!(showing(&header), Neither);
        assert_eq!(showing("yoanmarti@mac mirador % ls\nREADME.md  src\nyoanmarti@mac mirador % "), Neither);
    }

    /// Claude Code 2.1.336 after it received `NEXT`: our team's real
    /// dispatcher, its screen read through `mira read-screen`.
    const CLAUDE_RECEIVED: &str = "\
 ▐▛███▛█   Claude Code v2.1.336
▝▜██████▀  Sonnet 5.5 with medium effort · Claude Max
 ▝▝   ▝▝   ~/Workspace/mirador


❯ /clear

❯ [message from planner, via mira agent send]
  NEXT

  Ran 10 shell commands

⏺ Picking issue #316 off the queue. I'm creating its branch, then I'll read it and send it to the
  planner.
";

    /// Codex 0.173 after it received a two-line message from a `planner`
    /// and answered: real `codex` on Qwen 3.5 0.8B under `llama-server`,
    /// set up as `cmux-e2e`'s `tests/local_model.rs` does, the message sent
    /// by a second Codex role with `mira agent send coder`, the coder's
    /// screen read through `read-screen`; blank runs and the directory
    /// shortened.
    const CODEX_RECEIVED: &str = "\
  >_ OpenAI Codex (v0.173.0)
     ~/proj


› [message from planner, via mira agent send]
  Reply with only the word PELICAN.
  Second line: ignore it.


• PELICAN

  Worked for 11s • 00:25


› Ask Codex to do anything

  qwen default · ~/proj
";

    /// Pi 1.7.0 after a second message (taken as [`CODEX_RECEIVED`] was,
    /// with two Pi roles): blank rows above each message, under the
    /// update notice's rule or the answer before it. Pi puts no glyph
    /// before a message. Opened on its first row, as [`PI_WORKING`] is.
    const PI_RECEIVED_TWICE: &str = "─────────────────────────────────────────────────────────────────────


 [message from planner, via mira agent send]
 Reply with only the word PELICAN.
 Second line: ignore it.


 PELICAN


 [message from planner, via mira agent send]
 Reply with only the word HERON.
 Second line: ignore it.


 HERON

─────────────────────────────────────────────────────────────────────
";

    /// The spans [`received`] finds on `screen`, each as its row's text.
    fn colored(screen: &str) -> Vec<String> {
        colored_with(screen, &[])
    }

    /// [`colored`], with the bodies `seen` on earlier screens.
    fn colored_with(screen: &str, seen: &[SeenBody]) -> Vec<String> {
        let rows: Vec<&str> = screen.lines().collect();
        received(&rows, seen)
            .0
            .iter()
            .map(|s| rows[s.row].chars().skip(s.start).take(s.end - s.start).collect())
            .collect()
    }

    #[test]
    fn finds_a_received_message_in_each_harness() {
        let header = "[message from planner, via mira agent send]";
        assert_eq!(colored(CLAUDE_RECEIVED), [header, "NEXT"]);
        assert_eq!(
            received(&CLAUDE_RECEIVED.lines().collect::<Vec<_>>(), &[]).0[0],
            MessageSpan { row: 7, start: 2, end: 2 + header.chars().count() }
        );
        let pelican = [header, "Reply with only the word PELICAN.", "Second line: ignore it."];
        assert_eq!(colored(CODEX_RECEIVED), pelican);
        // Pi stops at its rule, OpenCode at its bare `┃`.
        assert_eq!(colored(PI_WORKING), pelican);
        assert_eq!(colored(OPENCODE_WORKING), pelican);
        let heron = [header, "Reply with only the word HERON.", "Second line: ignore it."];
        assert_eq!(colored(PI_RECEIVED_TWICE), [pelican, heron].concat());
    }

    #[test]
    fn a_mention_of_mira_agent_send_is_no_message() {
        for screen in [CLAUDE_WORKING, CODEX_WORKING, CLAUDE_IDLE, CODEX_IDLE, PI_IDLE, OPENCODE_IDLE] {
            assert_eq!(colored(screen), Vec::<String>::new(), "{screen}");
        }
        for row in [
            "⏺ I sent [message from planner, via mira agent send]",
            "$ mira agent send worker \"[message from planner, via mira agent send]\"",
            "> \"[message from planner, via mira agent send]\"",
            "❯ [message from , via mira agent send]",
            "❯ see [message from planner, via mira agent send]",
        ] {
            assert_eq!(colored(&format!("{row}\n  body\n")), Vec::<String>::new(), "{row}");
        }
        // An agent quoting the header on a row of its own: no glyph before
        // it and text above it. The same rows under a blank row, as Pi
        // draws a message, are one.
        let quoted = "  [message from planner, via mira agent send]\n  then the text\n";
        assert_eq!(colored(&format!("⏺ The header is:\n{quoted}")), Vec::<String>::new());
        assert_eq!(colored(&format!("  The header is:\n{quoted}")), Vec::<String>::new());
        let message = ["[message from planner, via mira agent send]", "then the text"];
        assert_eq!(colored(&format!("⏺ The header is:\n\n{quoted}")), message);
        assert_eq!(colored(&format!("━━━━\n{quoted}")), message);
    }

    #[test]
    fn finds_a_header_wrapped_over_two_rows() {
        // An agent wall tile, too narrow for the header on one row.
        let tile = "\
❯ [message from planner, via mira
  agent send]
  Tests pass.
   Indented, still the message.

  Ran 2 shell commands
";
        assert_eq!(
            colored(tile),
            ["[message from planner, via mira", "agent send]", "Tests pass.", "Indented, still the message."]
        );
        // Two rows that do not join into a header are none.
        assert_eq!(colored("❯ [message from planner, via mira\n  agent sent]\n  hi\n"), Vec::<String>::new());
        assert_eq!(colored("❯ [message from planner, via mira\n    agent send]\n"), Vec::<String>::new());
    }

    /// Claude Code's full-screen view scrolled up a step 7 message until
    /// its header is off the top: the top row pins the earlier step 6
    /// message, cut to one row, over step 7's body.
    const CLAUDE_FULL_SCREEN_PINNED: &str = "\
❯ [message from reviewer, via mira agent send] APPROVE step 6: all three changes are in …
  ✓ fix the scroll position after a resize
  ✓ keep the header colored while it shows
  ✓ tests pin both

⏺ Thanks. Committing step 7 now.
";

    #[test]
    fn colors_the_prompt_claude_code_pins_on_its_top_row() {
        let pinned = "[message from reviewer, via mira agent send] APPROVE step 6: all three changes are in …";
        assert_eq!(colored(CLAUDE_FULL_SCREEN_PINNED), [pinned]);
        assert_eq!(
            received(&CLAUDE_FULL_SCREEN_PINNED.lines().collect::<Vec<_>>(), &[]).0,
            [MessageSpan { row: 0, start: 2, end: 2 + pinned.chars().count() }]
        );
        // The person's own prompt right under it is theirs.
        let own = format!("❯ {pinned}\n❯ fix the build please\n  and the tests\n");
        assert_eq!(colored(&own), [pinned]);
        // Below the top row, or on it under Codex's `›` or no glyph, the
        // same form is the header and first line a Codex reading keys
        // shows: the header of the body under it. Claude Code pins only
        // at the top, so on its screen this is never seen lower down.
        let body = ["✓ fix the scroll position after a resize", "✓ keep the header colored while it shows", "✓ tests pin both"];
        let lower = format!("⏺ Done.\n\n  Ran 2 shell commands\n\n  ok\n{CLAUDE_FULL_SCREEN_PINNED}");
        assert_eq!(colored(&lower), [&[pinned][..], &body].concat());
        for glyph in ["›", " "] {
            let top = CLAUDE_FULL_SCREEN_PINNED.replacen('❯', glyph, 1);
            assert_eq!(colored(&top), [&[pinned][..], &body].concat(), "{glyph:?}");
        }
        // Nothing after the header: not pinned.
        assert_eq!(colored("❯ [message from reviewer, via mira agent send] \n"), ["[message from reviewer, via mira agent send]"]);
        assert_eq!(colored("❯ [message from re]viewer, via mira agent send] hi\n"), Vec::<String>::new());
        // A header alone on the top row is still the header of its body.
        assert_eq!(
            colored("❯ [message from reviewer, via mira agent send]\n  APPROVE step 6\n\n⏺ ok\n"),
            ["[message from reviewer, via mira agent send]", "APPROVE step 6"]
        );
    }

    /// Claude Code's full-screen view a few rows above
    /// [`CLAUDE_FULL_SCREEN_PINNED`]: step 7's header on screen, step 6
    /// pinned at the top.
    const CLAUDE_FULL_SCREEN_HEADER: &str = "\
❯ [message from reviewer, via mira agent send] APPROVE step 6: all three changes are in …
⏺ Committed step 6.

❯ [message from reviewer, via mira agent send]
  APPROVE step 7: the memory works.
  ✓ fix the scroll position after a resize
  ✓ keep the header colored while it shows
  ✓ tests pin both

⏺ Thanks. Committing step 7 now.
";

    /// The bodies [`received`] remembers from `screen`, given `seen`.
    fn remembered(screen: &str, seen: &[SeenBody]) -> Vec<SeenBody> {
        received(&screen.lines().collect::<Vec<_>>(), seen).1
    }

    fn closed(rows: &[&str]) -> SeenBody {
        SeenBody { rows: rows.iter().map(|r| r.to_string()).collect(), open: false }
    }

    fn open(rows: &[&str]) -> SeenBody {
        SeenBody { open: true, ..closed(rows) }
    }

    #[test]
    fn colors_a_body_whose_header_scrolled_off_by_memory() {
        let step7 = closed(&[
            "  APPROVE step 7: the memory works.",
            "  ✓ fix the scroll position after a resize",
            "  ✓ keep the header colored while it shows",
            "  ✓ tests pin both",
        ]);
        let seen = remembered(CLAUDE_FULL_SCREEN_HEADER, &[]);
        assert_eq!(seen, [step7]);
        let pinned = "[message from reviewer, via mira agent send] APPROVE step 6: all three changes are in …";
        let body = ["✓ fix the scroll position after a resize", "✓ keep the header colored while it shows", "✓ tests pin both"];
        assert_eq!(colored_with(CLAUDE_FULL_SCREEN_PINNED, &seen), [&[pinned][..], &body].concat());
        assert_eq!(colored(CLAUDE_FULL_SCREEN_PINNED), [pinned]);
        // A screen with no header leaves the memory as it was.
        assert_eq!(remembered(CLAUDE_FULL_SCREEN_PINNED, &seen), seen);
        // No pinned row: a message longer than the screen, its header
        // above it, is colored from the first row.
        let scrolled = "  ✓ keep the header colored while it shows\n  ✓ tests pin both\n\n⏺ Thanks.\n";
        assert_eq!(colored_with(scrolled, &seen), body[1..]);
        // The same rows indented otherwise are not the body's.
        assert_eq!(colored_with(&scrolled.replace("  ✓", "   ✓"), &seen), Vec::<String>::new());
    }

    /// A header the TUI draws with a space after it, as it may draw the one
    /// typed to a Codex reading keys, is a header alone on its row: its
    /// body is remembered and found again once the header scrolls off,
    /// also under a pinned row.
    #[test]
    fn a_header_with_a_trailing_space_is_remembered_with_its_body() {
        let header = "[message from reviewer, via mira agent send]";
        for glyph in ["❯", "›"] {
            let screen = format!("⏺ ok\n\n{glyph} {header} \n  a\n  b\n\n⏺ done\n");
            assert_eq!(colored(&screen), [header, "a", "b"], "{glyph}");
            let seen = remembered(&screen, &[]);
            assert_eq!(seen, [closed(&["  a", "  b"])], "{glyph}");
            assert_eq!(colored_with("  b\n\n⏺ done\n", &seen), ["b"], "{glyph}");
            let pinned = format!("{header} APPROVE step 6");
            assert_eq!(colored_with(&format!("❯ {pinned}\n  a\n  b\n\n⏺ done\n"), &seen), [pinned.as_str(), "a", "b"], "{glyph}");
        }
        // Its first line on the header's row (a Codex reading keys): only
        // the rows under it are the body remembered.
        let screen = format!("› {header} first \n  second\n\n• ok\n");
        let seen = remembered(&screen, &[]);
        assert_eq!(seen, [closed(&["  second"])]);
        assert_eq!(colored_with("  second\n\n• ok\n", &seen), ["second"]);
    }

    #[test]
    fn a_prompt_like_a_remembered_body_stays_the_persons() {
        let seen = remembered(CLAUDE_FULL_SCREEN_HEADER, &[]);
        let pinned = "[message from reviewer, via mira agent send] APPROVE step 6: all three changes are in …";
        // Under the pinned row, the person typing a row of the body.
        let own = format!("❯ {pinned}\n❯ ✓ fix the scroll position after a resize\n\n⏺ ok\n");
        assert_eq!(colored_with(&own, &seen), [pinned]);
        // The body's own rows lower on the screen, not at its top.
        let lower = "⏺ Done.\n\n  ✓ fix the scroll position after a resize\n  ✓ tests pin both\n";
        assert_eq!(colored_with(lower, &seen), Vec::<String>::new());
        // The person's prompt quoting a body row, scrolled so the quote is
        // on top: the row under it goes on, so the quote is no body's end.
        let quoting = "  ✓ tests pin both\n  why?\n\n⏺ Because\n";
        assert_eq!(colored_with(quoting, &seen), Vec::<String>::new());
        assert_eq!(colored_with(&format!("❯ {pinned}\n{quoting}"), &seen), [pinned]);
        // Ended as a body would be, it is one.
        assert_eq!(colored_with(&quoting.replace("  why?\n", ""), &seen), ["✓ tests pin both"]);
    }

    #[test]
    fn learns_a_message_longer_than_the_screen_as_it_scrolls() {
        let pinned = "[message from reviewer, via mira agent send] APPROVE step 7: the long one.";
        let numbered = |from: usize, to: usize| -> Vec<String> { (from..=to).map(|n| format!("  {n}. check number {n}")).collect() };
        // Claude Code's full-screen view: the conversation, then its box.
        let box_ = "──────────────────────────────────────────────────────────────── planner ─\n❯ \n────────────────────────────────────────────────────────────────────────────\n  ? for shortcuts\n";
        let screen = |top: &str, body: &[String], after: &str| format!("{top}\n{}\n{after}{box_}", body.join("\n"));
        let body_text = |from: usize, to: usize| -> Vec<String> { numbered(from, to).iter().map(|r| r.trim_start().to_string()).collect() };
        let remembered_rows = |to: usize| -> Vec<String> {
            let mut rows = vec!["  APPROVE step 7: the long one.".to_string()];
            rows.extend(numbered(1, to));
            rows
        };
        // Its header on screen, its body cut by the conversation's end.
        let first = screen(
            "⏺ Committed step 6.\n\n❯ [message from reviewer, via mira agent send]\n  APPROVE step 7: the long one.",
            &numbered(1, 4),
            "",
        );
        let seen = remembered(&first, &[]);
        assert_eq!(seen, [SeenBody { rows: remembered_rows(4), open: true }]);
        // Scrolled by a few rows: the rows seen, and the ones after them.
        let second = screen(&format!("❯ {pinned}"), &numbered(2, 8), "");
        assert_eq!(colored_with(&second, &seen), [vec![pinned.to_string()], body_text(2, 8)].concat());
        let seen = remembered(&second, &seen);
        assert_eq!(seen, [SeenBody { rows: remembered_rows(8), open: true }]);
        // Further on, to its end.
        let third = screen(&format!("❯ {pinned}"), &numbered(6, 10), "\n⏺ On it.\n\n✻ Working…\n");
        assert_eq!(colored_with(&third, &seen), [vec![pinned.to_string()], body_text(6, 10)].concat());
        let seen = remembered(&third, &seen);
        assert_eq!(seen, [SeenBody { rows: remembered_rows(10), open: false }]);
        // Jumped past what was seen, no row in common: not found, accepted
        // — the header or a scroll over the rows seen finds it again.
        let jumped = screen(&format!("❯ {pinned}"), &numbered(7, 10), "\n⏺ On it.\n\n");
        assert_eq!(colored_with(&jumped, &[SeenBody { rows: remembered_rows(4), open: true }]), [pinned]);
        // A closed body goes on no further: the person's prompt quoting
        // its last row, then more of their own text.
        let quoting = format!("  10. check number 10\n  and the rest of it?\n\n⏺ Sure.\n\n{box_}");
        assert_eq!(colored_with(&quoting, &seen), Vec::<String>::new());
    }

    /// Claude Code's input box under the conversation, from its rule on.
    const CLAUDE_BOX: &str = "──────────────────────────────────── worker ─\n❯ \n─────────────────────────────────────────────\n";

    /// A diff as Claude Code draws it, wrapped in a narrow pane. Opened on
    /// its first row, whose indentation a `\` would drop.
    const CLAUDE_DIFF: &str = "      818 -  do not count). `working`: its turn, or
          -it. `--force` restarts
      819 +  do not count). `working`: its turn, or shells it
          +left in the
";

    /// Tool output right under a message, no blank row between, is not
    /// the message's.
    #[test]
    fn a_body_ends_at_claude_codes_own_output() {
        let header = "[message from planner, via mira agent send]";
        for own in [format!("  ⎿  Added 4 lines\n{CLAUDE_DIFF}"), "  ⏺ Done.\n    More.\n".to_string()] {
            let screen = format!("❯ {header}\n  Step 2 is approved.\n  Commit it.\n{own}\n{CLAUDE_BOX}");
            assert_eq!(colored(&screen), [header, "Step 2 is approved.", "Commit it."], "{own}");
            assert_eq!(remembered(&screen, &[]), [closed(&["  Step 2 is approved.", "  Commit it."])], "{own}");
            // An open body going on stops there too.
            let seen = [open(&["  Step 1.", "  Step 2 is approved."])];
            let scrolled = format!("  Step 1.\n  Step 2 is approved.\n  Commit it.\n{own}\n{CLAUDE_BOX}");
            assert_eq!(colored_with(&scrolled, &seen), ["Step 1.", "Step 2 is approved.", "Commit it."], "{own}");
            assert_eq!(remembered(&scrolled, &seen), [closed(&["  Step 1.", "  Step 2 is approved.", "  Commit it."])], "{own}");
        }
    }

    /// A diff under the last rows of a message cut at the input box: its
    /// rows start deeper than any of the message's, and are not learned.
    #[test]
    fn an_open_body_takes_no_deeper_row() {
        let header = "[message from planner, via mira agent send]";
        let cut = format!("❯ {header}\n  Step 2 is approved.\n  - Commit it.\n    Then stop.\n{CLAUDE_BOX}");
        let seen = remembered(&cut, &[]);
        assert_eq!(seen, [open(&["  Step 2 is approved.", "  - Commit it.", "    Then stop."])]);
        let pinned = format!("{header} Step 1 is…");
        let scrolled = format!("❯ {pinned}\n  - Commit it.\n    Then stop.\n{CLAUDE_DIFF}  back at the body's column\n{CLAUDE_BOX}");
        assert_eq!(colored_with(&scrolled, &seen), [&pinned, "- Commit it.", "Then stop."]);
        // Nothing learned, and so the same again on the next draw.
        assert_eq!(remembered(&scrolled, &seen), seen);
        // Rows no deeper before the diff are learned, up to it.
        let more = scrolled.replace("Then stop.\n", "Then stop.\n  Thanks.\n");
        let learned = remembered(&more, &seen);
        assert_eq!(learned, [open(&["  Step 2 is approved.", "  - Commit it.", "    Then stop.", "  Thanks."])]);
        for seen in [&seen, &learned] {
            assert_eq!(colored_with(&more, seen), [&pinned, "- Commit it.", "Then stop.", "Thanks."]);
        }
        assert_eq!(remembered(&more, &learned), learned);
    }

    /// Claude Code's update notice and its new-message pill, drawn over the
    /// end of the conversation, are no rows of the message they cut.
    #[test]
    fn what_claude_code_draws_over_a_message_is_not_the_messages() {
        let header = "[message from planner, via mira agent send]";
        let notice = "                    ✔ Update installed · /restart to apply\n";
        let narrow = "  new task? /clea… · ✔ Update installed ·…\n";
        let pill = "  Three, wh 1 new message (click) ↓ d by the pill.\n";
        let pills = "  Three, w 12 new messages (click) ↓ d by the pill.\n";
        let rows = ["  One.", "  Two.", "  Three, which was covered by the pill.", "  Four."];
        for over in [notice.to_string(), narrow.to_string(), pill.to_string(), pills.to_string(), format!("{pill}{notice}")] {
            let cut = format!("❯ {header}\n  One.\n  Two.\n{over}{CLAUDE_BOX}");
            assert_eq!(colored(&cut), [header, "One.", "Two."], "{over}");
            let seen = remembered(&cut, &[]);
            assert_eq!(seen, [open(&rows[..2])], "{over}");
            // On the next scroll the rest is learned, up to the same rows.
            let scrolled = format!("{}\n{over}{CLAUDE_BOX}", rows.join("\n"));
            assert_eq!(colored_with(&scrolled, &seen), rows.map(str::trim_start), "{over}");
            assert_eq!(remembered(&scrolled, &seen), [open(&rows)], "{over}");
        }
        // A message that quotes them is not cut.
        let quoting = [
            "  ✔ Update installed · /restart to apply",
            "  the `1 new message (click) ↓` pill",
            "  and after the update installed, restart",
        ];
        let screen = format!("❯ {header}\n{}\n{CLAUDE_BOX}", quoting.join("\n"));
        assert_eq!(colored(&screen), [&[header][..], &quoting.map(str::trim_start)].concat());
        assert_eq!(remembered(&screen, &[]), [open(&quoting)]);
    }

    /// One row equal to an open body's last is easily a coincidence.
    #[test]
    fn an_open_body_goes_on_from_two_rows_not_one() {
        let seen = [open(&["  Run the tests.", "  Then:"])];
        let other = format!("  Then:\n  something of the agent's\n\n{CLAUDE_BOX}");
        assert_eq!(colored_with(&other, &seen), Vec::<String>::new());
        assert_eq!(remembered(&other, &seen), seen);
        let message = format!("  Run the tests.\n{other}");
        assert_eq!(colored_with(&message, &seen), ["Run the tests.", "Then:", "something of the agent's"]);
        assert_eq!(remembered(&message, &seen), [closed(&["  Run the tests.", "  Then:", "  something of the agent's"])]);
    }

    #[test]
    fn a_pi_message_ended_by_its_rule_goes_on_no_further() {
        let seen = remembered(PI_WORKING, &[]);
        let body = [" Reply with only the word PELICAN.", " Second line: ignore it."];
        assert_eq!(seen, [open(&body)]);
        // Scrolled so its last row is on top: under it, its rule, then
        // Pi's own text, as body-shaped as the message.
        let rule = "─".repeat(70);
        for after in [format!("{rule}\n PELICAN\n"), "\n\n PELICAN\n".to_string()] {
            let scrolled = format!("{}\n{after}\n{rule}\n~/work/app\n", body[1]);
            assert_eq!(colored_with(&scrolled, &seen), ["Second line: ignore it."], "{scrolled}");
        }
    }

    #[test]
    fn remembers_the_last_bodies_seen() {
        let message = |body: &[&str]| {
            let mut screen = "❯ [message from reviewer, via mira agent send]\n".to_string();
            for row in body {
                screen += &format!("  {row}\n");
            }
            screen + "\n⏺ ok\n"
        };
        // A longer view of a body replaces it; a shorter one is in it.
        let seen = vec![closed(&["  a"]), closed(&["  x"])];
        assert_eq!(remembered(&message(&["a", "b"]), &seen), [closed(&["  a", "  b"]), closed(&["  x"])]);
        let seen = vec![closed(&["  a", "  b"])];
        assert_eq!(remembered(&message(&["a"]), &seen), seen);
        assert_eq!(remembered(&message(&["c"]), &seen), [closed(&["  a", "  b"]), closed(&["  c"])]);
        // Seen cut by the screen's end, then whole: it is closed.
        assert_eq!(remembered(&message(&["a"]), &[open(&["  a"])]), [closed(&["  a"])]);
        assert_eq!(remembered("❯ [message from reviewer, via mira agent send]\n  a\n", &[]), [open(&["  a"])]);
        // The last twenty.
        let many: Vec<SeenBody> = (0..20).map(|n| closed(&[&format!("  m{n}")])).collect();
        let kept = remembered(&message(&["new"]), &many);
        assert_eq!(kept.len(), 20);
        assert_eq!(kept[0], closed(&["  m1"]));
        assert_eq!(kept[19], closed(&["  new"]));
    }

    /// A Codex that reads keys (Windows) shows the header and the message's
    /// first line on one row, the rest under it: found, and the whole row
    /// colored, also with the header wrapped in a narrow tile. Text before
    /// the header, or the header quoted in the middle of a line, is still
    /// no message.
    #[test]
    fn finds_a_message_whose_first_line_shares_the_header_row() {
        let screen = CODEX_RECEIVED.replace(
            "[message from planner, via mira agent send]\n  Reply",
            "[message from planner, via mira agent send] Reply",
        );
        assert_ne!(screen, CODEX_RECEIVED);
        assert_eq!(
            colored(&screen),
            ["[message from planner, via mira agent send] Reply with only the word PELICAN.", "Second line: ignore it."]
        );
        let tile = "❯ [message from planner, via mira\n  agent send] Tests pass.\n  More.\n\n  Ran 2 shell commands\n";
        assert_eq!(colored(tile), ["[message from planner, via mira", "agent send] Tests pass.", "More."]);
        for row in [
            "⏺ I sent [message from planner, via mira agent send] Reply with PELICAN.",
            "❯ see [message from planner, via mira agent send] Reply with PELICAN.",
            "• The header reads [message from planner, via mira agent send] and then the text.",
            "  The header reads [message from planner, via mira agent send] and then the text.",
        ] {
            assert_eq!(colored(&format!("{row}\n  body\n")), Vec::<String>::new(), "{row}");
        }
    }

    #[test]
    fn the_header_is_the_one_keystrokes_types() {
        let (paste, _) = keystrokes("hi", Some("dev-1"), None, false).unwrap();
        let typed = String::from_utf8(paste).unwrap();
        let header = typed.trim_start_matches("\x1b[200~").lines().next().unwrap().to_string();
        assert_eq!(colored(&format!("› {header}\n  hi\n")), [header.as_str(), "hi"]);
        // To a Codex that reads keys, the header and the first line share
        // their row, and are found as one.
        let (paste, _) = keystrokes("hi\nthere", Some("dev-1"), Some(cmux_protocol::Harness::Codex), true).unwrap();
        let typed = String::from_utf8(paste).unwrap();
        let first = typed.trim_start_matches("\x1b[200~").lines().next().unwrap().to_string();
        assert_eq!(first, format!("{header} hi"));
        assert_eq!(colored(&format!("› {first}\n  there\n")), [first.as_str(), "there"]);
    }

    #[test]
    fn tells_a_typed_message_still_in_its_box_from_one_that_went_in() {
        use cmux_protocol::Harness::{Claude, Codex, Pi};
        // Claude Code: still drawn after the Enter, or gone into a turn.
        let pasted = CLAUDE_IDLE.replace("❯ \n", "❯ [message from planner, via mira agent send]\n  hi\n");
        assert!(still_in_box(CLAUDE_IDLE, &pasted, &pasted));
        assert!(!typed_went_in(CLAUDE_IDLE, &pasted, &pasted, Some(Claude)));
        assert!(typed_went_in(CLAUDE_IDLE, &pasted, CLAUDE_WORKING, Some(Claude)));
        assert!(typed_went_in(CLAUDE_IDLE, &pasted, CLAUDE_IDLE, Some(Claude)));
        // Codex, a long paste shown as a placeholder: its footer changing,
        // or an Enter taken as a newline in the box, is not the message
        // going in; the box back to its placeholder is.
        let pasted = CODEX_IDLE.replace("› Ask Codex to do anything", "› [Pasted Content 1700 chars]");
        let footer = pasted.replace("? for shortcuts", "⏎ send   ⇧⏎ newline");
        let newline = pasted.replace("[Pasted Content 1700 chars]\n", "[Pasted Content 1700 chars]\n  \n");
        for now in [&pasted, &footer, &newline] {
            assert!(!typed_went_in(CODEX_IDLE, &pasted, now, Some(Codex)), "{now}");
        }
        assert!(typed_went_in(CODEX_IDLE, &pasted, CODEX_WORKING, Some(Codex)));
        assert!(typed_went_in(CODEX_IDLE, &pasted, CODEX_AFTER_A_TURN, Some(Codex)));
        // Steering a working Codex: its box empties under the status line.
        let steer = CODEX_WORKING.replace("› Ask Codex to do anything", "› and also the docs");
        assert!(still_in_box(CODEX_WORKING, &steer, &steer));
        assert!(typed_went_in(CODEX_WORKING, &steer, CODEX_WORKING, Some(Codex)));
        // Pi's box has no glyph: the whole screen, unchanged, is unsent.
        let pasted = PI_IDLE.replacen("\n\n", "\nReply with PELICAN.\n", 1);
        assert!(still_in_box(PI_IDLE, &pasted, &pasted));
        assert!(typed_went_in(PI_IDLE, &pasted, PI_WORKING, Some(Pi)));
        // A paste that showed nothing gives nothing to judge by.
        assert!(!still_in_box(CLAUDE_IDLE, CLAUDE_IDLE, CLAUDE_IDLE));
        assert!(!still_in_box(PI_IDLE, PI_IDLE, PI_IDLE));
    }

    #[test]
    fn a_wait_for_a_handed_message_ends_with_its_turn() {
        use AgentStatus::*;
        // Other turns' stops are not its end.
        assert_eq!(handed_wait(false, false, Some(Idle), Some(200), 100), None);
        assert_eq!(handed_wait(false, false, Some(Working), Some(200), 100), None);
        assert_eq!(handed_wait(true, false, Some(Working), Some(200), 100), Some(WaitEnd::Idle));
        assert_eq!(handed_wait(false, true, None, None, 100), Some(WaitEnd::Exited));
        // A question asked since it was sent ends it; one from before not.
        assert_eq!(handed_wait(false, false, Some(NeedsYou), Some(200), 100), Some(WaitEnd::NeedsYou));
        assert_eq!(handed_wait(false, false, Some(NeedsYou), Some(50), 100), None);
    }

    #[test]
    fn a_wait_ends_on_a_stop_after_it_began() {
        use AgentStatus::*;
        // Idle from before the message: keep waiting.
        let mut w = Wait { started_ms: 1000, seen_working: false };
        assert_eq!(w.observe(true, Some(Idle), Some(500)), None);
        assert_eq!(w.observe(true, Some(Working), Some(1100)), None);
        assert_eq!(w.observe(true, Some(Idle), Some(1200)), Some(WaitEnd::Idle));
        // Working and idle again between two looks: the change is enough.
        let mut quick = Wait { started_ms: 1000, seen_working: false };
        assert_eq!(quick.observe(true, Some(Idle), Some(1050)), Some(WaitEnd::Idle));
        let mut asked = Wait { started_ms: 1000, seen_working: true };
        assert_eq!(asked.observe(true, Some(NeedsYou), Some(900)), Some(WaitEnd::NeedsYou));
        assert_eq!(Wait::default().observe(false, None, None), Some(WaitEnd::Exited));
        // No status at all (no hooks): only its exit ends the wait.
        assert_eq!(Wait::default().observe(true, None, None), None);
        // Stopped with a shell still running: its own end, on the same
        // rule as idle.
        let mut shell = Wait { started_ms: 1000, seen_working: false };
        assert_eq!(shell.observe(true, Some(Background), Some(500)), None);
        assert_eq!(shell.observe(true, Some(Working), Some(1100)), None);
        assert_eq!(shell.observe(true, Some(Background), Some(1200)), Some(WaitEnd::Background));
        let mut quick = Wait { started_ms: 1000, seen_working: false };
        assert_eq!(quick.observe(true, Some(Background), Some(1050)), Some(WaitEnd::Background));
    }
}
