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

use std::time::Duration;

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

/// The bytes to write to the recipient's terminal: the message, said to be
/// from `from`, as one bracketed paste, then Enter as its own write — a TUI
/// that sees the paste and the Enter in one read can take the Enter as
/// part of the paste.
pub fn keystrokes(message: &str, from: Option<&str>) -> Result<(Vec<u8>, Vec<u8>), String> {
    let clean: String = message
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect::<String>()
        .replace('\t', "  ");
    let clean = clean.trim();
    if clean.is_empty() {
        return Err("the message is empty".into());
    }
    let body = match from {
        Some(from) => format!("{HEADER_START}{from}{HEADER_END}\n{clean}"),
        None => clean.to_string(),
    };
    let mut paste = b"\x1b[200~".to_vec();
    paste.extend_from_slice(body.as_bytes());
    paste.extend_from_slice(b"\x1b[201~");
    Ok((paste, b"\r".to_vec()))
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
/// up to trailing spaces. Anything else before it — Claude Code's `⏺`, a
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
/// OpenCode's bare `┃`), or starting left of that column (Pi's `──`
/// rule), or the screen's end. A message with a blank line of its own is
/// thus colored only up to it — accepted, for a rule that needs nothing
/// but the screen.
///
/// The alternative, remembering the exact text sent to each pane and
/// matching it, was not taken: the TUI re-wraps, indents and truncates
/// what it shows, and it would be state kept per pane for little gain.
pub fn received(rows: &[&str]) -> Vec<MessageSpan> {
    let rows: Vec<Vec<char>> = rows.iter().map(|r| r.chars().collect()).collect();
    let mut spans = Vec::new();
    let mut i = 0;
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
        while let Some(line) = rows.get(row) {
            if !line.iter().take(col).all(|&c| is_gutter(c)) || line.iter().skip(col).all(|c| c.is_whitespace()) {
                break;
            }
            spans.push(span(row, line, col));
            row += 1;
        }
        i = row;
    }
    spans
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

fn is_header(text: &str) -> bool {
    text.strip_prefix(HEADER_START)
        .and_then(|rest| rest.strip_suffix(HEADER_END))
        .is_some_and(|name| !name.is_empty() && !name.contains(['[', ']']))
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
/// handles each key, not when it arrived: `/new`, four plain characters in
/// one write, is short enough for 400 ms from the write, more than the
/// whole 180 ms window again. A message is not; [`SubmitWatch`] decides
/// when its Enter goes.
pub fn enter_delay(harness: Option<cmux_protocol::Harness>) -> std::time::Duration {
    use std::time::Duration;
    match harness {
        Some(cmux_protocol::Harness::Codex) => Duration::from_millis(400),
        _ => Duration::from_millis(120),
    }
}

/// The input box showing all of the message and holding still this long,
/// none of the pane's output held back: no key of it is still on its way.
const SETTLE: Duration = Duration::from_millis(1500);
/// With the screen unreadable, the pane printing nothing this long after
/// it printed something: the message is in, as far as can be told.
const BLIND: Duration = Duration::from_secs(3);
/// The input box changed but cannot be read as the message, not even its
/// start ([`Reading::Unknown`]), and has held still this long: in, with
/// no burst of keys still in flight.
const UNSURE: Duration = Duration::from_secs(10);
/// Nothing moving this long: Codex stopped taking the message in.
const STALL: Duration = Duration::from_secs(120);
/// Unreadable this long after an Enter: its outcome cannot be seen.
const READ_GRACE: Duration = Duration::from_secs(10);
/// The most Enters pressed for one message.
const ENTERS: u32 = 3;
/// However it goes, the longest a send waits.
const CAP: Duration = Duration::from_secs(30 * 60);
/// What Codex (0.165, 0.167) shows in an empty input box, whitespace
/// dropped as [`composer`] drops it.
const EMPTY_HINT: &str = "AskCodextodoanything";
/// How Codex's placeholder for a burst of keys starts, whitespace dropped.
const PLACEHOLDER: &str = "[PastedContent";

/// What came of typing a message into an agent's pane. Something of it
/// was written in every case; nothing written is an error, and only that
/// is ever tried again ([`delivery`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typed {
    /// Its Enter went: to a Codex, the message was seen to leave its input
    /// box after it.
    Submitted,
    /// To a Codex: an Enter went once all of it was in, but the screen
    /// could not be read to see it go — and a second Enter is never
    /// pressed blind.
    Unconfirmed,
    /// Typed but not submitted, and why: it never all arrived, it stayed
    /// in a Codex's input box through every Enter, or its Enter could not
    /// be written.
    Unsubmitted(String),
}

impl Typed {
    /// As `mira agent send` reads it from the app.
    pub fn label(&self) -> &'static str {
        match self {
            Typed::Submitted => "submitted",
            Typed::Unconfirmed => "unconfirmed",
            Typed::Unsubmitted(_) => "unsubmitted",
        }
    }

    /// What the sender is told of it; nothing for a message submitted.
    pub fn note(&self) -> Option<String> {
        match self {
            Typed::Submitted => None,
            Typed::Unconfirmed => Some("Enter was pressed, but its screen could not be read to see the message go".into()),
            Typed::Unsubmitted(why) => Some(format!("the message was typed but not submitted: {why}")),
        }
    }
}

/// What a pane's deliverer keeps of its try at typing the message at the
/// head of the queue: `typed`, or an error when nothing of it could be
/// written. Anything typed is done with — recorded with what came of it
/// and taken off the queue, never typed again: a message left in a Codex's
/// box would be there twice, and one whose Enter went unseen could be sent
/// twice. Only a message none of which was written (None) is tried again,
/// on the deliverer's next look.
pub fn delivery(typed: Result<Typed, String>) -> Option<Typed> {
    typed.ok()
}

/// What a send to a Codex does next ([`SubmitWatch::next`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    Wait,
    Enter,
    Done(Typed),
}

/// One look at a Codex's pane, `at` after the message was written to it.
#[derive(Debug, Clone, Copy)]
pub struct Look<'a> {
    pub at: Duration,
    /// Since the pane last printed, when it has since the message was
    /// written: gone by only while its screen cannot be read.
    pub quiet: Option<Duration>,
    /// Its output is held back until the app's window draws what it has
    /// (`pty::Output::paused`): the screen read may be behind Codex, and
    /// no output says nothing of it.
    pub paused: bool,
    /// Its screen, when it could be read.
    pub screen: Option<&'a str>,
}

/// Decides, look by look, when a message typed into a Codex has all
/// arrived, when to press Enter, and whether that submitted it: once, and
/// never half of it, however slowly Codex takes it in.
///
/// Codex on Windows gets no bracketed paste, so each character is a key
/// event it handles as it gets to it — a few hundred a second, or two or
/// three deep into a long conversation — and an Enter that comes while it
/// still works through them is a newline in the box (its paste-burst
/// guard, [`enter_delay`]) or half the message sent. No fixed wait fits
/// both, so this goes by what Codex shows:
///
/// - In: the box's own lines ([`composer`]) hold the whole message from
///   its start, its characters or placeholders and keys that add up to
///   exactly it ([`Self::reads`]). Nothing else on the screen counts: not
///   the footer under the box, nor the status line over it.
/// - Every Enter, the first or another, waits for that box to hold still
///   for [`SETTLE`], none of the pane's output held back for the app's
///   window (the read would be behind): every key of it has been handled,
///   and an Enter written now comes after them. Not for the pane to stop
///   printing: a Codex sent to with `--force` mid-turn (without it, the
///   message waits in the queue for the turn to end) redraws its status
///   line every second until the turn is over, and the person's keys are
///   held all the while. It takes the Enter into that turn — 0.167.1 does
///   — and its box empties.
/// - Again, [`ENTERS`] in all, while the box still holds the message:
///   Codex took the Enter as a newline. Submitted once two reads show the
///   message gone.
/// - A screen that cannot be read: in once the pane has printed nothing
///   for [`BLIND`], unless its output is held back — all there is to go
///   by. That Enter is not checked, nor pressed again: unconfirmed.
/// - Nothing moving for [`STALL`]: given up unsubmitted, rather than half
///   sent — the whole message in a box whose output stays held back too.
#[derive(Debug, Clone)]
pub struct SubmitWatch {
    /// The message as typed, its paste brackets taken off.
    message: Vec<char>,
    /// The text in the input box before the message ([`composer`]): read
    /// before it was written, or else as first read after.
    before: Option<String>,
    /// Entered on [`UNSURE`]'s rule: the message is told by the box
    /// differing from `before`, not by its contents.
    unsure: bool,
    shown: Option<String>,
    shown_since: Duration,
    unreadable_since: Option<Duration>,
    entered_at: Option<Duration>,
    enters: u32,
    gone: u32,
}

impl SubmitWatch {
    /// For `paste`, the message as [`keystrokes`] types it, into a pane
    /// whose screen was `before` it was written, when that could be read.
    pub fn new(paste: &[u8], before: Option<&str>) -> Self {
        let text = String::from_utf8_lossy(paste);
        let text = text.trim_start_matches("\x1b[200~").trim_end_matches("\x1b[201~");
        SubmitWatch {
            message: text.chars().collect(),
            before: before.map(|screen| composer(input_box(screen))),
            unsure: false,
            shown: None,
            shown_since: Duration::ZERO,
            unreadable_since: None,
            entered_at: None,
            enters: 0,
            gone: 0,
        }
    }

    /// The Enters pressed so far.
    pub fn enters(&self) -> u32 {
        self.enters
    }

    pub fn next(&mut self, look: Look) -> Next {
        match look.screen {
            Some(screen) => {
                self.unreadable_since = None;
                let shown = input_box(screen);
                if self.before.is_none() {
                    self.before = Some(composer(shown));
                }
                if self.shown.as_deref() != Some(shown) {
                    self.shown = Some(shown.to_string());
                    self.shown_since = look.at;
                }
            }
            None => {
                self.unreadable_since.get_or_insert(look.at);
            }
        }
        if look.at >= CAP {
            return Next::Done(Typed::Unsubmitted(format!("not done after {} minutes", CAP.as_secs() / 60)));
        }
        match self.entered_at {
            None => self.landing(&look),
            Some(entered) => self.after_enter(&look, entered),
        }
    }

    fn landing(&mut self, look: &Look) -> Next {
        if let (Some(_), Some(shown)) = (look.screen, self.shown.as_deref()) {
            let still = look.at.saturating_sub(self.shown_since);
            let text = composer(shown);
            let reading = self.reads(&text);
            if reading == Reading::All && settled(look, still) {
                return self.enter(look.at);
            }
            // A box that cannot be read as the message at all (a pane so
            // narrow Codex scrolls even its placeholder): changed, and
            // still so long that no burst is in flight. One that shows
            // only the message's start waits for the rest.
            let unknown = reading == Reading::Unknown
                && self.before.as_deref() != Some(text.as_str())
                && !is_empty_box(&text);
            if unknown && still >= UNSURE && !look.paused {
                self.unsure = true;
                return self.enter(look.at);
            }
            if still >= STALL {
                let secs = STALL.as_secs();
                return Next::Done(Typed::Unsubmitted(if reading == Reading::All {
                    format!("the whole message sat in its input box for {secs}s, its output held back for the window all the while")
                } else {
                    format!("its input box stopped changing for {secs}s without the whole message in it")
                }));
            }
            return Next::Wait;
        }
        let blind = look.at.saturating_sub(self.unreadable_since.unwrap_or(look.at));
        if look.quiet.is_some_and(|q| q >= BLIND) && blind >= BLIND && !look.paused {
            return self.enter(look.at);
        }
        if look.quiet.unwrap_or(look.at) >= STALL {
            return Next::Done(Typed::Unsubmitted(format!(
                "its screen could not be read, and it printed nothing for {}s",
                STALL.as_secs()
            )));
        }
        Next::Wait
    }

    fn after_enter(&mut self, look: &Look, entered: Duration) -> Next {
        let (Some(_), Some(shown)) = (look.screen, self.shown.as_deref()) else {
            let since = self.unreadable_since.unwrap_or(look.at).max(entered);
            return if look.at.saturating_sub(since) >= READ_GRACE {
                Next::Done(Typed::Unconfirmed)
            } else {
                Next::Wait
            };
        };
        // Landed unrecognized, it is there until the box is empty or as it
        // was before it.
        let present = if self.unsure {
            let text = composer(shown);
            !is_empty_box(&text) && self.before.as_deref() != Some(text.as_str())
        } else {
            self.holds(shown)
        };
        if !present {
            self.gone += 1;
            return if self.gone >= 2 { Next::Done(Typed::Submitted) } else { Next::Wait };
        }
        self.gone = 0;
        if settled(look, look.at.saturating_sub(self.shown_since.max(entered))) {
            if self.enters < ENTERS {
                return self.enter(look.at);
            }
            return Next::Done(Typed::Unsubmitted(format!("it was still in its input box after {ENTERS} Enters")));
        }
        if look.at.saturating_sub(entered) >= STALL {
            return Next::Done(Typed::Unsubmitted(format!(
                "it was still in its input box {}s after an Enter",
                STALL.as_secs()
            )));
        }
        Next::Wait
    }

    fn enter(&mut self, at: Duration) -> Next {
        self.enters += 1;
        self.entered_at = Some(at);
        self.gone = 0;
        Next::Enter
    }

    /// Whether the input box `shown` holds the whole message, read from its
    /// start in the box's own lines ([`composer`], [`Self::reads`]). A
    /// footer or a status line that reads like the message's end is not
    /// it, and nor is a box with only its start.
    fn holds(&self, shown: &str) -> bool {
        self.reads(&composer(shown)) == Reading::All
    }

    /// How much of the message `text`, the input box's ([`composer`]), is,
    /// matched from the message's start: Codex's placeholders for bursts of
    /// its keys each for that many of its characters, whitespace and all,
    /// and what it took as keys for the next of its own —
    /// `[Pasted Content 1733 chars]T[Pasted Content 1155 chars]` is all of
    /// 2889. A burst still coming shows nothing until it flushes, so a box
    /// short of the whole message by any count is only its start.
    fn reads(&self, text: &str) -> Reading {
        let message = &self.message;
        let spaces = |at: usize| message[at..].iter().take_while(|c| c.is_whitespace()).count();
        // Where the whitespace dropped from the box fell, inside a
        // placeholder or typed beside it, is not known: each place the
        // message may be up to is followed.
        let mut places = vec![0];
        let mut rest = text;
        while let Some(key) = rest.chars().next() {
            let mut next = Vec::new();
            match placeholder(rest) {
                Some((count, after)) => {
                    for &at in &places {
                        next.extend((0..=spaces(at)).map(|skip| at + skip + count));
                    }
                    rest = after;
                }
                None => {
                    for &at in &places {
                        let at = at + spaces(at);
                        if message.get(at) == Some(&key) {
                            next.push(at + 1);
                        }
                    }
                    rest = &rest[key.len_utf8()..];
                }
            }
            next.retain(|&at| at <= message.len());
            next.sort_unstable();
            next.dedup();
            if next.is_empty() {
                return Reading::Unknown;
            }
            places = next;
        }
        if places.iter().any(|&at| at + spaces(at) == message.len()) {
            Reading::All
        } else {
            Reading::Start
        }
    }
}

/// How much of a message an input box shows ([`SubmitWatch::reads`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    All,
    /// Its start, and not yet the rest.
    Start,
    /// Not the message as far as can be told: scrolled, cut short, or
    /// something else.
    Unknown,
}

/// Whether the box, still for `still`, has held still long enough for an
/// Enter, with none of the pane's output held back.
fn settled(look: &Look, still: Duration) -> bool {
    still >= SETTLE && !look.paused
}

/// The count of the placeholder `rest` starts with, whitespace dropped
/// (`[PastedContent1733chars]`), and what follows it.
fn placeholder(rest: &str) -> Option<(usize, &str)> {
    let after = rest.strip_prefix(PLACEHOLDER)?;
    let digits = after.find(|c: char| !c.is_ascii_digit())?;
    let count = after[..digits].parse().ok()?;
    Some((count, after[digits..].strip_prefix("chars]")?))
}

/// The text in an input box ([`input_box`]): the box's own lines,
/// whitespace dropped — a narrow box wraps a placeholder too — and its
/// glyph taken off. Codex draws its footer under the box after a blank
/// line, so that last block of lines is not the box; a box with blank
/// lines of its own (a message's paragraphs) keeps them. One block is all
/// box.
fn composer(input_box: &str) -> String {
    let blank = |l: &&str| l.trim().is_empty();
    let lines: Vec<&str> = input_box.lines().collect();
    let end = lines.iter().rposition(|l| !blank(l)).map_or(0, |last| last + 1);
    let own = lines[..end].iter().rposition(blank).unwrap_or(end);
    let text: String = lines[..own].iter().flat_map(|l| l.chars()).filter(|c| !c.is_whitespace()).collect();
    match text.strip_prefix(['›', '>']) {
        Some(rest) => rest.to_string(),
        None => text,
    }
}

/// Whether `text` ([`composer`]) is an input box with nothing in it:
/// blank, or Codex's hint for an empty one, perhaps cut short by a narrow
/// pane but at least its "Ask Codex".
fn is_empty_box(text: &str) -> bool {
    text.is_empty() || (text.starts_with("AskCodex") && EMPTY_HINT.starts_with(text))
}

/// `screen` from its last selection line on (see [`showing`]), or all of
/// it when it has none.
fn input_box(screen: &str) -> &str {
    selection_line(screen).map_or(screen, |at| &screen[at..])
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
/// it is at work is its status line, the last one above the box: `•
/// Working (2s • esc to interrupt)`, its first words changing with what it
/// does — the parenthesis, which a bullet of its answer saying the same
/// words lacks. Any other harness: no. Claude Code takes a message typed
/// mid-turn at its next tool call. agy keeps a message typed mid-turn and
/// runs it after the turn (its `queuedMessages` setting, `queue` by
/// default), so it needs no holding either.
pub fn at_work_on_screen(screen: &str, harness: Option<cmux_protocol::Harness>) -> bool {
    if harness != Some(cmux_protocol::Harness::Codex) {
        return false;
    }
    let Some(at) = selection_line(screen) else { return false };
    screen[..at]
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .is_some_and(|l| l.trim_start().starts_with('•') && l.contains("esc to interrupt)"))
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
            Some(AgentStatus::NeedsYou) if self.seen_working || changed_since => Some(WaitEnd::NeedsYou),
            _ => None,
        }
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
        let (paste, enter) = keystrokes("Tests pass.\nPlease review\tsrc/auth.rs", Some("dev-1")).unwrap();
        assert_eq!(
            String::from_utf8(paste).unwrap(),
            "\x1b[200~[message from dev-1, via mira agent send]\nTests pass.\nPlease review  src/auth.rs\x1b[201~"
        );
        assert_eq!(enter, b"\r");
        // An escape cannot end the paste early and type the rest.
        let (evil, _) = keystrokes("hi\x1b[201~\rrm -rf ~\x03", None).unwrap();
        let evil = String::from_utf8(evil).unwrap();
        assert_eq!(evil, "\x1b[200~hi[201~rm -rf ~\x1b[201~");
        assert_eq!(evil.matches('\x1b').count(), 2);
        assert!(keystrokes(" \n\x07 ", None).is_err());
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

    const MESSAGE: &str = "please look at the parser change in src/parse.rs, then reply only OK";

    /// An idle Codex's screen: `input` in its box, under its last turn and
    /// over its footer.
    fn codex(input: &str) -> String {
        format!("• Done.\n\n› {input}\n\n  100% context left\n")
    }

    /// The same once it has submitted the message: in its history, the box
    /// empty again, as Codex 0.167.1 draws an empty one.
    fn submitted() -> String {
        format!("› {MESSAGE}\n\n{}", codex("Ask Codex to do anything"))
    }

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// A look at `screen` just as the pane printed.
    fn seen(at_ms: u64, screen: &str) -> Look<'_> {
        Look { at: ms(at_ms), quiet: Some(Duration::ZERO), paused: false, screen: Some(screen) }
    }

    fn unseen(at_ms: u64, quiet_ms: Option<u64>, paused: bool) -> Look<'static> {
        Look { at: ms(at_ms), quiet: quiet_ms.map(ms), paused, screen: None }
    }

    fn watch_look(at_ms: u64, screen: &str, quiet_ms: u64) -> Look<'_> {
        Look { quiet: Some(ms(quiet_ms)), ..seen(at_ms, screen) }
    }

    fn watch() -> SubmitWatch {
        SubmitWatch::new(&keystrokes(MESSAGE, Some("planner")).unwrap().0, None)
    }

    /// The message as [`watch`]'s is typed, and as the box shows it all.
    fn typed() -> String {
        format!("[message from planner, via mira agent send]\n{MESSAGE}")
    }

    /// Plays looks every 200 ms from `from` until the watch says other than
    /// wait: what it said, and when. The pane prints when its screen
    /// changes, and is unreadable where `screen` gives none.
    fn until(watch: &mut SubmitWatch, from: u64, screen: impl Fn(u64) -> Option<String>) -> (Next, u64) {
        let (mut at, mut last, mut printed) = (from, None, from);
        loop {
            let now = screen(at);
            if now.is_some() && now != last {
                printed = at;
                last = now.clone();
            }
            let next = watch.next(Look { at: ms(at), quiet: Some(ms(at - printed)), paused: false, screen: now.as_deref() });
            if next != Next::Wait {
                return (next, at);
            }
            at += 200;
            assert!(at < from + 60 * 60 * 1000, "never decided");
        }
    }

    /// Plays looks every 200 ms at `screen`, unchanging, the pane printing
    /// at every one (a working Codex), until the watch says other than
    /// wait: what it said, and when.
    fn printing(watch: &mut SubmitWatch, screen: &str) -> (Next, u64) {
        let mut at = 0;
        loop {
            match watch.next(seen(at, screen)) {
                Next::Wait => at += 200,
                next => return (next, at),
            }
            assert!(at < 60 * 60 * 1000, "never decided");
        }
    }

    /// Two or three characters a second, as deep into a long conversation,
    /// with a pause now and then longer than it waits for the box to hold:
    /// no Enter until all of it is in, however long that takes.
    #[test]
    fn a_message_trickling_in_gets_its_enter_only_once_it_is_all_in() {
        let mut watch = watch();
        let chars: Vec<char> = typed().chars().collect();
        let mut at = 0;
        for n in 1..=chars.len() {
            at += if n % 10 == 0 { 2_000 } else { 400 };
            let typed: String = chars[..n].iter().collect();
            let screen = codex(&typed);
            assert_eq!(watch.next(seen(at, &screen)), Next::Wait, "{n} of {} in", chars.len());
            assert_eq!(watch.next(seen(at + 199, &screen)), Next::Wait, "{n} of {} in", chars.len());
        }
        let (next, entered) = until(&mut watch, at + 200, |_| Some(codex(&typed())));
        assert_eq!(next, Next::Enter);
        assert!(entered >= at + 1_500, "held still {} ms first", entered - at);
    }

    #[test]
    fn a_message_submitted_by_its_enter_is_confirmed() {
        let mut watch = watch();
        let (next, entered) = until(&mut watch, 0, |_| Some(codex(&typed())));
        assert_eq!(next, Next::Enter);
        // Its history shows it: still not the box.
        let (next, _) = until(&mut watch, entered + 200, |_| Some(submitted()));
        assert_eq!(next, Next::Done(Typed::Submitted));
        assert_eq!(watch.enters(), 1);
    }

    /// A Codex working on a turn, sent to with `--force`: its status line
    /// ticks every second above a box that holds all of the message, the
    /// pane printing all the while. Enter once the box has held still for
    /// the settle time, not once the turn is over — the person's keys are
    /// held until then — and the message taken into the turn, as Codex
    /// 0.167.1 takes it, its box empty again, is the message gone.
    #[test]
    fn a_working_codex_gets_its_enter_once_its_box_holds_still() {
        let working = |at: u64, rest: &str| format!("• Working ({}s • esc to interrupt)\n\n{rest}\n\n  100% context left\n", 40 + at / 1_000);
        let mut watch = watch();
        let mut at = 0;
        let entered = loop {
            // Printed just now, every look.
            match watch.next(seen(at, &working(at, &format!("› {}", typed())))) {
                Next::Wait => at += 200,
                next => break (next, at),
            }
        };
        assert_eq!(entered, (Next::Enter, 1_600), "within the settle time and one look");
        let taken = |at: u64| format!("› {MESSAGE}\n\n{}", working(at, "› Ask Codex to do anything"));
        assert_eq!(watch.next(seen(1_800, &taken(1_800))), Next::Wait);
        assert_eq!(watch.next(seen(2_000, &taken(2_000))), Next::Done(Typed::Submitted));
        assert_eq!(watch.enters(), 1);
    }

    /// The fake `codex` of cmux-e2e as it draws: a bare `› `, the paste
    /// echoed after it line by line, and no footer under the box; once a
    /// message is sent, its status line over a bare `› ` again. The box is
    /// all of what follows its glyph: Enter once it holds still, and the
    /// message gone after it.
    #[test]
    fn a_box_with_no_footer_under_it_is_all_box() {
        let mut watch = watch();
        let echoed = format!("fake codex ready\n› {}\n", typed());
        assert_eq!(until(&mut watch, 0, |_| Some(echoed.clone())), (Next::Enter, 1_600));
        let working = format!("{echoed}• Working (0s • esc to interrupt)\n\n› ");
        let (next, _) = until(&mut watch, 1_800, |_| Some(working.clone()));
        assert_eq!((next, watch.enters()), (Next::Done(Typed::Submitted), 1));
    }

    /// A message that ends as it starts, the box holding only that start
    /// and the pane printing all the while: what reads like its end is its
    /// start. No Enter; given up once the box has stalled.
    #[test]
    fn a_box_with_the_start_of_a_message_that_ends_as_it_starts_gets_no_enter() {
        let message = "abcdefghijklmnopqrstuvwx then the rest of the instructions, abcdefghijklmnopqrstuvwx";
        let mut watch = SubmitWatch::new(&keystrokes(message, None).unwrap().0, None);
        let (next, at) = printing(&mut watch, &codex("abcdefghijklmnopqrstuvwx"));
        assert!(matches!(next, Next::Done(Typed::Unsubmitted(_))), "{next:?}");
        assert!(at >= 120_000 && watch.enters() == 0, "entered at {at}");
    }

    /// A message that reads like Codex's footer, sent to an empty box: the
    /// footer under the box is not the box. No Enter, the box read before
    /// the message or not.
    #[test]
    fn a_footer_that_reads_like_the_message_is_not_the_box() {
        let empty = codex("Ask Codex to do anything");
        for before in [None, Some(empty.as_str())] {
            let mut watch = SubmitWatch::new(&keystrokes("context left", None).unwrap().0, before);
            let (next, at) = printing(&mut watch, &empty);
            assert!(matches!(next, Next::Done(Typed::Unsubmitted(_))), "{before:?}: {next:?}");
            assert!(at >= 120_000 && watch.enters() == 0, "{before:?}: entered at {at}");
        }
    }

    /// A short message with paragraphs, typed into the box as keys: the box
    /// shows its blank lines, and is read down to the footer. All of it
    /// gets its Enter; all but its last paragraph does not.
    #[test]
    fn a_message_with_blank_lines_of_its_own_is_read_down_to_the_footer() {
        let message = "Fix the parser.\n\nThe test in src/parse.rs fails.\n\nReply only OK";
        let paste = keystrokes(message, None).unwrap().0;
        let boxed = |text: &str| codex(&text.replace('\n', "\n  "));
        let mut watch = SubmitWatch::new(&paste, None);
        assert_eq!(until(&mut watch, 0, |_| Some(boxed(message))), (Next::Enter, 1_600));
        let mut watch = SubmitWatch::new(&paste, None);
        let (next, _) = until(&mut watch, 0, |_| Some(boxed("Fix the parser.\n\nThe test in src/parse.rs fails.")));
        assert!(matches!(next, Next::Done(Typed::Unsubmitted(_))), "{next:?}");
        assert_eq!(watch.enters(), 0);
    }

    /// The whole message in a box that holds still, but the pane's output
    /// held back for the window at every look: no Enter, and given up at
    /// the stall rather than holding the person's keys until the cap.
    #[test]
    fn a_whole_message_whose_output_stays_held_back_is_given_up_at_the_stall() {
        let mut watch = watch();
        let screen = codex(&typed());
        for at in (0..120_000).step_by(200) {
            assert_eq!(watch.next(Look { paused: true, ..seen(at, &screen) }), Next::Wait, "{at}");
        }
        let next = watch.next(Look { paused: true, ..seen(120_000, &screen) });
        assert!(matches!(&next, Next::Done(Typed::Unsubmitted(why)) if why.contains("held back")), "{next:?}");
        assert_eq!(watch.enters(), 0);
    }

    /// The Enter came while Codex still counted the message a paste: a
    /// newline under it. Pressed again once the box holds still, and once
    /// is enough.
    #[test]
    fn an_enter_taken_as_a_newline_is_pressed_again() {
        let mut watch = watch();
        let (_, entered) = until(&mut watch, 0, |_| Some(codex(&typed())));
        let newline = |_| Some(codex(&format!("{}\n  ", typed())));
        let (next, again) = until(&mut watch, entered + 200, newline);
        assert_eq!(next, Next::Enter);
        assert!(again >= entered + 1_500);
        let (next, _) = until(&mut watch, again + 200, |_| Some(submitted()));
        assert_eq!(next, Next::Done(Typed::Submitted));
        assert_eq!(watch.enters(), 2);
    }

    #[test]
    fn a_message_that_stays_through_every_enter_is_not_submitted() {
        let mut watch = watch();
        let mut at = 0;
        for enters in 1..=3 {
            let (next, when) = until(&mut watch, at, |_| Some(codex(&typed())));
            assert_eq!(next, Next::Enter, "Enter #{enters}");
            at = when + 200;
        }
        let (next, _) = until(&mut watch, at, |_| Some(codex(&typed())));
        assert!(matches!(next, Next::Done(Typed::Unsubmitted(_))), "{next:?}");
        assert_eq!(watch.enters(), 3);
    }

    /// One that stops coming in is left unsent, never half submitted.
    #[test]
    fn a_message_that_stops_coming_in_is_given_up_unsent() {
        let mut watch = watch();
        let (next, at) = until(&mut watch, 0, |_| Some(codex(&typed()[..64])));
        assert!(matches!(next, Next::Done(Typed::Unsubmitted(_))), "{next:?}");
        assert!(at >= 120_000);
        assert_eq!(watch.enters(), 0);
    }

    /// All of the message in the box and the box still, but the pane's
    /// output held back for the app's window to draw it: the screen read
    /// may be behind Codex. No Enter, first or again, until that is over.
    #[test]
    fn no_enter_while_its_output_is_held_back_for_the_window() {
        let mut watch = watch();
        let screen = codex(&typed());
        for at in (0..10_000).step_by(200) {
            let held = Look { paused: true, ..seen(at, &screen) };
            assert_eq!(watch.next(held), Next::Wait, "held back at {at}");
        }
        assert_eq!(watch.next(seen(10_000, &screen)), Next::Enter);
        let newline = codex(&format!("{}\n  ", typed()));
        for at in (10_200..20_000).step_by(200) {
            let held = Look { paused: true, ..seen(at, &newline) };
            assert_eq!(watch.next(held), Next::Wait, "held back after the Enter at {at}");
        }
        assert_eq!(watch.next(seen(20_000, &newline)), Next::Enter);
        assert_eq!(watch.enters(), 2);
    }

    /// What Codex 0.167.1 on Windows did with a 2900-character message: a
    /// burst of its first keys shown as a placeholder, the rest still
    /// coming a key at a time, the box still now and then meanwhile. No
    /// Enter until the message's own end shows.
    #[test]
    fn a_placeholder_for_part_of_the_message_is_not_all_of_it() {
        let text: String = watch().message.iter().collect();
        let head = text.find("look").unwrap();
        let part = format!("[Pasted Content {head} chars]look at the parser");
        let mut watch = watch();
        let (next, at) = until(&mut watch, 0, |_| Some(codex(&part)));
        assert!(matches!(next, Next::Done(Typed::Unsubmitted(_))), "stalled, never entered: {next:?}");
        assert_eq!(watch.enters(), 0);
        let mut watch = self::watch();
        for at in (0..5_000).step_by(200) {
            assert_eq!(watch.next(seen(at, &codex(&part))), Next::Wait);
        }
        let rest = format!("[Pasted Content {head} chars]{}", &text[head..]);
        let (next, entered) = until(&mut watch, 5_000, |_| Some(codex(&rest)));
        assert_eq!(next, Next::Enter);
        assert!(entered >= 6_500 && at >= 120_000);
    }

    /// A 3,000-character message shown as a placeholder for 2,850 of them:
    /// the rest is in a burst Codex shows nothing of until it ends. No
    /// Enter for any count but the whole message's.
    #[test]
    fn a_placeholder_short_of_the_message_never_counts() {
        let long = format!("{} reply only OK", "a".repeat(2_986));
        assert_eq!(long.chars().count(), 3_000);
        let paste = keystrokes(&long, None).unwrap().0;
        for count in [2_850, 2_999, 3_001] {
            let mut watch = SubmitWatch::new(&paste, None);
            let (next, at) = until(&mut watch, 0, |_| Some(codex(&format!("[Pasted Content {count} chars]"))));
            assert!(matches!(next, Next::Done(Typed::Unsubmitted(_))), "{count}: {next:?}");
            assert!(at >= 120_000 && watch.enters() == 0, "{count}");
        }
        let mut watch = SubmitWatch::new(&paste, None);
        assert_eq!(until(&mut watch, 0, |_| Some(codex("[Pasted Content 3000 chars]"))).0, Next::Enter);
    }

    /// The box read before the paste as it really is, empty: a placeholder
    /// for 2,850 of 3,000 characters, or a plain start of the message that
    /// stops coming in, has changed it, but is recognizably not all of the
    /// message. No Enter for either, however long all holds still: unsent
    /// once it has stalled.
    #[test]
    fn a_box_showing_only_the_start_of_the_message_gets_no_enter() {
        let empty = codex("Ask Codex to do anything");
        let long = format!("{} reply only OK", "a".repeat(2_986));
        let short = keystrokes(MESSAGE, Some("planner")).unwrap().0;
        for (paste, start) in [
            (keystrokes(&long, None).unwrap().0, "[Pasted Content 2850 chars]".to_string()),
            (short, format!("[message from planner, via mira agent send]\n{}", &MESSAGE[..20])),
        ] {
            let mut watch = SubmitWatch::new(&paste, Some(&empty));
            let (next, at) = until(&mut watch, 0, |_| Some(codex(&start)));
            assert!(matches!(next, Next::Done(Typed::Unsubmitted(_))), "{start}: {next:?}");
            assert!(at >= 120_000 && watch.enters() == 0, "{start}: entered at {at}");
        }
    }

    /// What it did with the same message the next time: two bursts and a
    /// key between them, the message's end inside the second. Whitespace
    /// at a burst's edge is in one placeholder or the other, or typed
    /// between them, and the box does not show which.
    #[test]
    fn placeholders_that_add_up_to_the_message_are_all_of_it() {
        let message = watch().message;
        let len = message.len();
        let half = len / 2;
        let space = message.iter().position(|c| *c == ' ').unwrap();
        for bursts in [
            format!("[Pasted Content {half} chars]{}[Pasted Content {} chars]", message[half], len - half - 1),
            format!("[Pasted Content {space} chars][Pasted Content {} chars]", len - space),
            format!("[Pasted Content {} chars][Pasted Content {} chars]", space + 1, len - space - 1),
            format!("[Pasted Content {space} chars] [Pasted Content {} chars]", len - space - 1),
        ] {
            let mut watch = watch();
            let (next, entered) = until(&mut watch, 0, |_| Some(codex(&bursts)));
            assert_eq!((next, entered), (Next::Enter, 1_600), "{bursts}");
        }
        for short in [
            format!("[Pasted Content {half} chars]{}[Pasted Content 3 chars]", message[half]),
            format!("[Pasted Content {half} chars]#[Pasted Content {} chars]", len - half - 1),
        ] {
            let mut watch = watch();
            let (next, _) = until(&mut watch, 0, |_| Some(codex(&short)));
            assert!(matches!(next, Next::Done(Typed::Unsubmitted(_))), "{short}: {next:?}");
        }
    }

    /// A pane 13 columns wide, as one came up in the sandbox: Codex wraps
    /// its placeholder, and scrolls even that. Wrapped, it is still read;
    /// scrolled, it is told by the box having changed and held still for
    /// 10 s, the pane printing or not, and gone once the box is empty again.
    #[test]
    fn a_narrow_box_wraps_and_scrolls_the_placeholder() {
        let chars = watch().message.len();
        let mut watch = watch();
        let wrapped = format!("› [Pasted\n  Content\n  {chars}\n  chars]\n\n  gpt-6 xhig…\n");
        let (next, entered) = until(&mut watch, 0, |_| Some(wrapped.clone()));
        assert_eq!((next, (1_500..2_000).contains(&entered)), (Next::Enter, true));

        let mut watch = self::watch();
        let empty = "› Ask Codex  \n\n  gpt-6 xhig…\n";
        let scrolled = format!("› Content   ↑\n  {chars}\n  chars]\n\n  gpt-6 xhig…\n");
        assert_eq!(watch.next(seen(200, empty)), Next::Wait);
        let mut at = 400;
        let entered = loop {
            match watch.next(seen(at, &scrolled)) {
                Next::Wait => at += 200,
                next => break (next, at),
            }
        };
        assert_eq!(entered, (Next::Enter, 10_400), "box still 10 s");
        assert_eq!(watch.next(seen(10_600, &scrolled)), Next::Wait);
        assert_eq!(watch.next(seen(10_800, empty)), Next::Wait);
        assert_eq!(watch.next(seen(11_000, empty)), Next::Done(Typed::Submitted));
    }

    /// The same narrow pane, its box first read with part of the message
    /// in it already. What an empty box looks like is the screen read
    /// before the message was written, or Codex's own hint: the message
    /// gone after one Enter, not still there.
    #[test]
    fn an_empty_box_after_the_enter_is_the_message_gone() {
        let chars = watch().message.len();
        let partial = "› [message from\n  planner, via\n\n  gpt-6 xhig…\n";
        let scrolled = format!("› Content   ↑\n  {chars}\n  chars]\n\n  gpt-6 xhig…\n");
        // A hint this does not know: empty because it is as it was.
        let hinted = "› Explain this\n\n  gpt-6 xhig…\n";
        let empty = "› Ask Codex  \n\n  gpt-6 xhig…\n";
        for (before, after) in [(Some(hinted), hinted), (None, empty)] {
            let mut watch = SubmitWatch::new(&keystrokes(MESSAGE, Some("planner")).unwrap().0, before);
            assert_eq!(watch.next(watch_look(200, partial, 0)), Next::Wait);
            let mut at = 400;
            let entered = loop {
                match watch.next(watch_look(at, &scrolled, at - 400)) {
                    Next::Wait => at += 200,
                    next => break (next, at),
                }
            };
            assert_eq!(entered, (Next::Enter, 10_400), "read before: {before:?}");
            let (next, _) = until(&mut watch, 10_600, |_| Some(after.to_string()));
            assert_eq!((next, watch.enters()), (Next::Done(Typed::Submitted), 1), "read before: {before:?}");
        }
    }

    /// Bracketed, as Codex gets it where the terminal passes one on: a long
    /// paste shows as a placeholder for all of it.
    #[test]
    fn a_long_paste_shown_as_a_placeholder_lands_and_goes() {
        let chars = watch().message.len();
        let mut watch = watch();
        let (next, entered) = until(&mut watch, 0, |_| Some(codex(&format!("[Pasted Content {chars} chars]"))));
        assert_eq!(next, Next::Enter);
        let (next, _) = until(&mut watch, entered + 200, |_| Some(codex("Ask Codex to do anything")));
        assert_eq!(next, Next::Done(Typed::Submitted));
    }

    /// With the screen unreadable — the app's window not drawing — one
    /// Enter once the pane has gone quiet; never a second, and the send
    /// says it could not see it go.
    #[test]
    fn an_unreadable_screen_gets_one_enter_and_is_unconfirmed() {
        let mut watch = watch();
        assert_eq!(watch.next(unseen(200, None, false)), Next::Wait, "nothing printed yet");
        assert_eq!(watch.next(unseen(2_000, Some(1_000), false)), Next::Wait, "printing");
        assert_eq!(watch.next(unseen(3_500, Some(2_500), false)), Next::Wait);
        assert_eq!(watch.next(unseen(4_000, Some(3_000), false)), Next::Enter);
        for at in (4_200..14_000).step_by(200) {
            assert_eq!(watch.next(unseen(at, Some(at - 1_000), false)), Next::Wait, "{at}");
        }
        assert_eq!(watch.next(unseen(14_000, Some(13_000), false)), Next::Done(Typed::Unconfirmed));
        assert_eq!(watch.enters(), 1);
    }

    /// A pane whose output waits on the window to draw it prints nothing:
    /// that is not Codex done. No Enter, and given up once it has waited
    /// long enough.
    #[test]
    fn output_held_back_for_the_window_is_not_quiet() {
        let mut watch = watch();
        for at in (5_000..121_000).step_by(1_000) {
            assert_eq!(watch.next(unseen(at, Some(at - 1_000), true)), Next::Wait, "{at}");
        }
        assert!(matches!(watch.next(unseen(121_000, Some(120_000), true)), Next::Done(Typed::Unsubmitted(_))));
        assert_eq!(watch.enters(), 0);
    }

    /// Readable until the Enter, then not: what became of it cannot be
    /// seen, so no second Enter.
    #[test]
    fn a_screen_lost_after_the_enter_is_unconfirmed() {
        let mut watch = watch();
        let (_, entered) = until(&mut watch, 0, |_| Some(codex(&typed())));
        let (next, at) = until(&mut watch, entered + 200, |_| None);
        assert_eq!(next, Next::Done(Typed::Unconfirmed));
        assert!(at >= entered + 10_000);
        assert_eq!(watch.enters(), 1);
    }

    /// A queued message is typed once: whatever came of it once anything
    /// of it was written, it leaves the queue with that; only one none of
    /// which was written is tried again.
    #[test]
    fn a_queued_message_is_typed_once_whatever_came_of_it() {
        for typed in [Typed::Submitted, Typed::Unconfirmed, Typed::Unsubmitted("still in its input box".into())] {
            assert_eq!(delivery(Ok(typed.clone())), Some(typed));
        }
        assert_eq!(delivery(Err("its terminal has not started".into())), None);
    }

    /// How the app says what came of a message, as `mira agent send` reads
    /// it: a word, and a note but for one submitted.
    #[test]
    fn what_came_of_a_message_is_said_in_a_word_and_a_note() {
        let unsubmitted = Typed::Unsubmitted("it stopped coming in".into());
        assert_eq!(
            [Typed::Submitted.label(), Typed::Unconfirmed.label(), unsubmitted.label()],
            ["submitted", "unconfirmed", "unsubmitted"]
        );
        assert_eq!(Typed::Submitted.note(), None);
        assert!(Typed::Unconfirmed.note().unwrap().contains("could not be read"));
        assert!(unsubmitted.note().unwrap().ends_with("not submitted: it stopped coming in"));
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
        let rows: Vec<&str> = screen.lines().collect();
        received(&rows)
            .iter()
            .map(|s| rows[s.row].chars().skip(s.start).take(s.end - s.start).collect())
            .collect()
    }

    #[test]
    fn finds_a_received_message_in_each_harness() {
        let header = "[message from planner, via mira agent send]";
        assert_eq!(colored(CLAUDE_RECEIVED), [header, "NEXT"]);
        assert_eq!(
            received(&CLAUDE_RECEIVED.lines().collect::<Vec<_>>())[0],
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

    #[test]
    fn the_header_is_the_one_keystrokes_types() {
        let (paste, _) = keystrokes("hi", Some("dev-1")).unwrap();
        let typed = String::from_utf8(paste).unwrap();
        let header = typed.trim_start_matches("\x1b[200~").lines().next().unwrap().to_string();
        assert_eq!(colored(&format!("› {header}\n  hi\n")), [header.as_str(), "hi"]);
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
    }
}
