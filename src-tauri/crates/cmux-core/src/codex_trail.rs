//! What a Codex agent did, turn by turn, read from the rollout Codex
//! writes as it goes (`$CODEX_HOME/sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl`)
//! into the same [`TrailTurn`]s as a Claude Code transcript (`trail`).
//!
//! Each line is `{timestamp, type, payload}`. A turn runs from an
//! `event_msg` `task_started` to its `task_complete` (or `turn_aborted`),
//! both naming its `turn_id`. What the agent did is in `item_completed`
//! events: a `CommandExecution` carries its command, exit code, output
//! and times, and the other tool items (`FileChange`, `McpToolCall`,
//! `WebSearch`, `ImageView`, …) theirs. Codex 0.163 runs its tools from a
//! script, the `exec` custom tool, so that call and its `wait` are only
//! the wrapper and are left out. Calls made as `function_call` or
//! `custom_tool_call` with any other name (what earlier versions wrote for
//! `shell` and `apply_patch`) are actions, paired with their `…_output` by
//! `call_id`. Nothing here is a documented format either: every field is
//! optional, and a line that does not parse is skipped.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use cmux_protocol::{ActionDetail, ActionStatus, TrailAction, TrailTurn, TranscriptSummary, TurnEnd};
use serde_json::Value;

use crate::trail::{head, one_line, stamp, summarize, turn};
use crate::transcript::{context_window, parse_timestamp, text, Feed};

/// Items that are the conversation, not something the agent did.
const NOT_ACTIONS: &[&str] =
    &["UserMessage", "AgentMessage", "Reasoning", "ContextCompaction", "HookPrompt", "EnteredReviewMode", "ExitedReviewMode"];
/// Code mode's own calls: the script its tools run in, and waiting on it.
const WRAPPERS: &[&str] = &["exec", "wait"];
/// What an item's result is in: not part of its input.
const OUTPUT_KEYS: &[&str] = &["aggregated_output", "result", "results", "error"];

/// A Codex rollout, added up into turns.
#[derive(Debug, Default)]
pub struct CodexTrail {
    turns: Vec<TrailTurn>,
    /// Turns by their Codex `turn_id`.
    by_id: HashMap<String, usize>,
    /// Calls awaiting their output: where their action is.
    pending: HashMap<String, (usize, usize)>,
}

impl Feed for CodexTrail {
    fn feed(&mut self, line: &str) {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let ms = entry["timestamp"].as_str().and_then(parse_timestamp);
        let p = &entry["payload"];
        match (entry["type"].as_str(), p["type"].as_str()) {
            (Some("event_msg"), Some("task_started")) => {
                let at = p["started_at"].as_u64().map(|s| s * 1000).or(ms);
                self.turns.push(turn(None, at));
                if let Some(id) = text(&p["turn_id"]) {
                    self.by_id.insert(id, self.turns.len() - 1);
                }
            }
            (Some("event_msg"), Some("task_complete" | "turn_aborted")) => {
                let Some(t) = self.turn_of(p) else { return };
                stamp(&mut self.turns[t], ms);
                // What it called and never heard back from, it never will.
                for &(pt, a) in self.pending.values() {
                    if pt == t {
                        self.turns[t].actions[a].status = ActionStatus::Interrupted;
                    }
                }
            }
            (Some("event_msg"), Some("user_message")) => self.prompt(p, text(&p["message"]), ms),
            (Some("event_msg"), Some("item_completed")) => self.item(p, ms),
            (Some("response_item"), Some("function_call" | "custom_tool_call" | "local_shell_call")) => self.call(p, ms),
            (Some("response_item"), Some(kind)) if kind.ends_with("_call_output") => self.output(p, ms),
            _ => {}
        }
    }
}

impl CodexTrail {
    pub fn turns(&self) -> &[TrailTurn] {
        &self.turns
    }

    /// The turn an entry names, else the latest one, else a new one: a
    /// rollout read from its middle, or one from before turn ids.
    fn turn_of(&mut self, p: &Value) -> Option<usize> {
        let named = p["turn_id"]
            .as_str()
            .or(p["internal_chat_message_metadata_passthrough"]["turn_id"].as_str())
            .and_then(|id| self.by_id.get(id).copied());
        named.or(self.turns.len().checked_sub(1))
    }

    fn turn_for_action(&mut self, p: &Value, ms: Option<u64>) -> usize {
        self.turn_of(p).unwrap_or_else(|| {
            self.turns.push(turn(None, ms));
            self.turns.len() - 1
        })
    }

    /// The first user message of a turn is its prompt.
    fn prompt(&mut self, p: &Value, prompt: Option<String>, ms: Option<u64>) {
        let Some(prompt) = prompt else { return };
        let t = self.turn_for_action(p, ms);
        let turn = &mut self.turns[t];
        if turn.prompt.is_none() {
            let full = crate::trail::turn(Some(&prompt), None);
            (turn.prompt, turn.text) = (full.prompt, full.text);
        }
        stamp(turn, ms);
    }

    fn item(&mut self, p: &Value, ms: Option<u64>) {
        let item = &p["item"];
        let Some(kind) = text(&item["type"]) else { return };
        if kind == "UserMessage" {
            let said: Vec<&str> = item["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect();
            return self.prompt(p, Some(said.join("\n")).filter(|s| !s.is_empty()), ms);
        }
        if NOT_ACTIONS.contains(&kind.as_str()) {
            return;
        }
        let Some(id) = text(&item["id"]) else { return };
        let started = p["started_at_ms"].as_u64();
        let duration = match (started, p["completed_at_ms"].as_u64()) {
            (Some(s), Some(e)) => Some(e.saturating_sub(s)),
            _ => item["duration"]["secs"].as_u64().map(|s| s * 1000 + item["duration"]["nanos"].as_u64().unwrap_or(0) / 1_000_000),
        };
        let exit_code = item["exit_code"].as_i64().and_then(|c| i32::try_from(c).ok());
        let failed = item_failed(item);
        let t = self.turn_for_action(p, ms);
        let turn = &mut self.turns[t];
        turn.actions.push(TrailAction {
            summary: item_summary(&kind, item),
            // An Extension says what it is in its own kind (`web_search`).
            kind: crate::trail::action_kind(match kind.as_str() {
                "Extension" => item["kind"].as_str().unwrap_or_default(),
                k => k,
            }),
            tool: kind,
            id,
            started_ms: started.or(ms),
            duration_ms: duration,
            status: if failed { ActionStatus::Error } else { ActionStatus::Ok },
            exit_code,
            output: head(&item_output(item)),
        });
        stamp(turn, ms);
    }

    fn call(&mut self, p: &Value, ms: Option<u64>) {
        let tool = text(&p["name"]).unwrap_or_else(|| p["type"].as_str().unwrap_or_default().to_string());
        if WRAPPERS.contains(&tool.as_str()) {
            return;
        }
        let Some(id) = text(&p["call_id"]).or_else(|| text(&p["id"])) else { return };
        let input = call_input(p);
        let t = self.turn_for_action(p, ms);
        let turn = &mut self.turns[t];
        self.pending.insert(id.clone(), (t, turn.actions.len()));
        turn.actions.push(TrailAction {
            summary: call_summary(&tool, &input),
            kind: crate::trail::action_kind(&tool),
            tool,
            id,
            started_ms: ms,
            duration_ms: None,
            status: ActionStatus::Running,
            exit_code: None,
            output: String::new(),
        });
        stamp(turn, ms);
    }

    fn output(&mut self, p: &Value, ms: Option<u64>) {
        let Some((t, a)) = p["call_id"].as_str().and_then(|id| self.pending.remove(id)) else {
            return;
        };
        stamp(&mut self.turns[t], ms);
        let action = &mut self.turns[t].actions[a];
        let (output, exit_code) = call_output(&p["output"]);
        action.duration_ms = ms.zip(action.started_ms).map(|(end, start)| end.saturating_sub(start));
        action.exit_code = exit_code;
        action.status = if exit_code.is_some_and(|c| c != 0) { ActionStatus::Error } else { ActionStatus::Ok };
        action.output = head(&output);
    }
}

/// What a Codex rollout adds up to, in the terms of a Claude Code
/// transcript's [`TranscriptSummary`], for the activity panel and the
/// agent status bar. Codex writes its own counts: each `token_count` event
/// carries the session's running `total_token_usage`, the last model
/// call's `last_token_usage`, and its `model_context_window`; each
/// `turn_context` the model. Its `input_tokens` include the cached ones,
/// and its `output_tokens` the reasoning.
#[derive(Debug, Default)]
pub struct CodexStats {
    model: Option<String>,
    tokens: u64,
    context: u64,
    window: Option<u64>,
    tool_calls: u32,
    started_ms: Option<u64>,
    last_ms: Option<u64>,
}

impl Feed for CodexStats {
    fn feed(&mut self, line: &str) {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if let Some(ms) = entry["timestamp"].as_str().and_then(parse_timestamp) {
            self.started_ms.get_or_insert(ms);
            self.last_ms = Some(ms);
        }
        let p = &entry["payload"];
        match (entry["type"].as_str(), p["type"].as_str()) {
            (Some("turn_context"), _) => {
                if let Some(model) = text(&p["model"]) {
                    self.model = Some(model);
                }
            }
            (Some("event_msg"), Some("token_count")) => self.token_count(&p["info"]),
            // Counted as the trail counts its actions.
            (Some("event_msg"), Some("item_completed")) => {
                let item = &p["item"];
                let kind = item["type"].as_str().unwrap_or("UserMessage");
                if kind != "UserMessage" && !NOT_ACTIONS.contains(&kind) && item["id"].is_string() {
                    self.tool_calls += 1;
                }
            }
            (Some("response_item"), Some("function_call" | "custom_tool_call" | "local_shell_call")) => {
                let tool = p["name"].as_str().unwrap_or_default();
                if !WRAPPERS.contains(&tool) {
                    self.tool_calls += 1;
                }
            }
            _ => {}
        }
    }
}

impl CodexStats {
    /// Fresh tokens are what a Claude transcript counts: input not read
    /// from the cache, plus output. The context is the last call's input,
    /// as a Claude transcript's is its last reply's.
    fn token_count(&mut self, info: &Value) {
        let n = |usage: &Value, key: &str| usage[key].as_u64().unwrap_or(0);
        let total = &info["total_token_usage"];
        if total.is_object() {
            self.tokens = n(total, "input_tokens").saturating_sub(n(total, "cached_input_tokens")) + n(total, "output_tokens");
        }
        let last = &info["last_token_usage"];
        if last.is_object() {
            self.context = n(last, "input_tokens");
        }
        if let Some(window) = info["model_context_window"].as_u64() {
            self.window = Some(window);
        }
    }

    /// The window Codex reported wins over the table's guess.
    pub fn summary(&self) -> TranscriptSummary {
        TranscriptSummary {
            model: self.model.clone(),
            tokens: self.tokens,
            context: self.context,
            context_window: self.window.or_else(|| self.model.as_deref().and_then(context_window)),
            tool_calls: self.tool_calls,
            // OpenAI's prices are not known here: its replies are real and
            // not in a cost, never counted as free.
            cost_usd: None,
            unpriced: self.tokens > 0,
            tasks: None,
            started_ms: self.started_ms,
            last_ms: self.last_ms,
            context_only: false,
        }
    }
}

/// A command as it was typed: Codex runs `["/bin/zsh", "-lc", "<script>"]`.
fn command_text(command: &Value) -> Option<String> {
    match command {
        Value::String(s) => Some(s.clone()),
        Value::Array(words) => {
            let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
            match words.as_slice() {
                [_, flag, script] if matches!(*flag, "-lc" | "-c") => Some(script.to_string()),
                [] => None,
                _ => Some(words.join(" ")),
            }
        }
        _ => None,
    }
}

/// The files a patch touches, from its `*** Update/Add/Delete File:` lines.
fn patch_paths(patch: &str) -> Option<String> {
    let paths: Vec<&str> = patch
        .lines()
        .filter_map(|l| {
            ["*** Update File: ", "*** Add File: ", "*** Delete File: "]
                .iter()
                .find_map(|p| l.strip_prefix(p))
        })
        .map(str::trim)
        .collect();
    (!paths.is_empty()).then(|| paths.join(", "))
}

/// A command that is a patch (`apply_patch <<EOF …`) is summed up as one.
fn command_summary(command: &str) -> String {
    match patch_paths(command) {
        Some(paths) => one_line(&paths),
        None => one_line(command),
    }
}

fn item_summary(kind: &str, item: &Value) -> String {
    let said = match kind {
        "CommandExecution" => command_text(&item["command"]).map(|c| command_summary(&c)),
        // By path, as a map or a list.
        "FileChange" => {
            let paths: Vec<String> = match &item["changes"] {
                Value::Object(map) => map.keys().cloned().collect(),
                Value::Array(list) => list.iter().filter_map(|c| text(&c["path"])).collect(),
                _ => Vec::new(),
            };
            (!paths.is_empty()).then(|| one_line(&paths.join(", ")))
        }
        "ImageView" => text(&item["path"]).map(|p| one_line(&p)),
        "WebSearch" | "Extension" => text(&item["query"]).map(|q| one_line(&q)),
        "McpToolCall" => match (text(&item["server"]), text(&item["tool"])) {
            (Some(server), Some(tool)) => Some(format!("{server}.{tool}")),
            _ => None,
        },
        _ => None,
    };
    said.unwrap_or_else(|| {
        let mut rest = item.clone();
        if let Some(map) = rest.as_object_mut() {
            map.retain(|k, _| !matches!(k.as_str(), "id" | "type" | "status") && !OUTPUT_KEYS.contains(&k.as_str()));
        }
        summarize(kind, &rest)
    })
}

/// Whether an item says it failed: by its status, a non-zero exit code,
/// or an error it carries (an MCP call's, which keeps its status).
fn item_failed(item: &Value) -> bool {
    matches!(item["status"].as_str(), Some("failed" | "declined" | "error"))
        || item["exit_code"].as_i64().is_some_and(|c| c != 0)
        || item["error"].is_string()
        || item["error"].is_object()
}

/// What an item says came of it.
fn item_output(item: &Value) -> String {
    OUTPUT_KEYS
        .iter()
        .find_map(|k| match &item[*k] {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            other => serde_json::to_string_pretty(other).ok(),
        })
        .unwrap_or_default()
}

/// A call's input: `function_call` arguments are a JSON string,
/// `custom_tool_call` input free text, `local_shell_call` an action.
fn call_input(p: &Value) -> Value {
    if let Some(args) = p["arguments"].as_str() {
        return serde_json::from_str(args).unwrap_or_else(|_| Value::String(args.to_string()));
    }
    if !p["input"].is_null() {
        return p["input"].clone();
    }
    p["action"].clone()
}

fn call_summary(tool: &str, input: &Value) -> String {
    if let Some(patch) = input.as_str().and_then(patch_paths).or_else(|| input["input"].as_str().and_then(patch_paths)) {
        return one_line(&patch);
    }
    let command = command_text(&input["command"]).or_else(|| text(&input["cmd"]));
    if let Some(command) = command.filter(|_| matches!(tool, "shell" | "exec_command" | "container.exec" | "local_shell_call")) {
        return command_summary(&command);
    }
    match input {
        Value::String(s) => one_line(&format!("{tool}: {s}")),
        _ => summarize(tool, input),
    }
}

/// An output's text and the exit code it reports: a string, a list of
/// `input_text` parts, or (in earlier versions) JSON with
/// `metadata.exit_code`; else a `Process exited with code N` line.
fn call_output(output: &Value) -> (String, Option<i32>) {
    let text = match output {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| match p["type"].as_str() {
                Some("input_image") => Some("[image]".to_string()),
                _ => p["text"].as_str().map(str::to_string),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    if let Ok(json) = serde_json::from_str::<Value>(&text) {
        if let Some(code) = json["metadata"]["exit_code"].as_i64() {
            let body = json["output"].as_str().unwrap_or_default().to_string();
            return (body, i32::try_from(code).ok());
        }
    }
    let code = text.lines().find_map(|l| {
        l.strip_prefix("Process exited with code ")
            .or_else(|| l.strip_prefix("Exit code: "))
            .and_then(|c| c.trim().parse().ok())
    });
    (text, code)
}

/// One action's full input and output, read from the rollout at `path`
/// by its item id or call id: absent when the rollout is gone or holds
/// no such action.
pub fn action_detail(path: &Path, id: &str) -> Option<ActionDetail> {
    let file = std::fs::File::open(path).ok()?;
    let mut detail: Option<ActionDetail> = None;
    for line in std::io::BufReader::new(file).lines() {
        let Ok(line) = line else { break };
        if !line.contains(id) {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(&line) else { continue };
        let p = &entry["payload"];
        let item = &p["item"];
        if p["type"] == "item_completed" && item["id"] == id {
            let mut input = item.clone();
            if let Some(map) = input.as_object_mut() {
                map.retain(|k, _| !OUTPUT_KEYS.contains(&k.as_str()));
            }
            let output = item_output(item);
            return Some(ActionDetail {
                id: id.to_string(),
                tool: text(&item["type"]).unwrap_or_default(),
                input: serde_json::to_string_pretty(&input).unwrap_or_default(),
                is_error: item_failed(item),
                output: Some(output),
            });
        }
        if p["call_id"] != id {
            continue;
        }
        match p["type"].as_str() {
            Some(kind) if kind.ends_with("_call_output") => {
                if let Some(d) = detail.as_mut() {
                    let (output, code) = call_output(&p["output"]);
                    d.is_error = code.is_some_and(|c| c != 0);
                    d.output = Some(output);
                    return detail;
                }
            }
            Some(_) => {
                let input = call_input(p);
                detail = Some(ActionDetail {
                    id: id.to_string(),
                    tool: text(&p["name"]).unwrap_or_default(),
                    input: match &input {
                        Value::String(s) => s.clone(),
                        other => serde_json::to_string_pretty(other).unwrap_or_default(),
                    },
                    output: None,
                    is_error: false,
                });
            }
            None => {}
        }
    }
    detail
}

/// What a [`RolloutTail`] tells of a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RolloutEvent {
    /// A turn began on `prompt`, its first user message: how a message
    /// handed over with `codex queue` is known to have started, by its
    /// text, since a queued message runs whenever Codex gets to it.
    /// `turn` is Codex's `turn_id`, when the rollout names it.
    Started { prompt: String, turn: Option<String> },
    /// A turn already running when Mirador began following the rollout
    /// ([`RolloutTail::at_end`]): its start was missed, and with it the
    /// prompt, so it is no handed message's start — only work going on.
    Running { turn: Option<String> },
    Ended { end: TurnEnd, turn: Option<String> },
}

/// Follows a rollout as it grows, for the starts and ends of its turns:
/// what Claude Code's hooks tell of its turns, Codex writes only here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RolloutTail {
    pub path: PathBuf,
    offset: u64,
    /// Turns already ended, so a turn ends once whatever its lines say.
    ended: HashSet<String>,
    /// Turns whose start was told, so a turn starts once: Codex writes
    /// its prompt twice (`user_message`, then a `UserMessage` item) in
    /// some versions, and only the item in others.
    started: HashSet<String>,
    /// The turn the latest `task_started` began: whose prompt an
    /// older `user_message`, which names no turn, is.
    current: Option<String>,
    /// A turn was open where following began: told as
    /// [`RolloutEvent::Running`] once a line of it is appended, since a
    /// Codex killed mid-turn leaves one open for good.
    open: bool,
    /// The open turn is known to run ([`RolloutTail::running_if_written_since`]):
    /// told as [`RolloutEvent::Running`] on the next read.
    running: bool,
}

impl RolloutTail {
    /// From the end of `path` as it is now: the turns it holds already
    /// ended before Mirador looked, and are not logged (again). One its
    /// last `task_started` began and nothing ended yet is open: running —
    /// a restored pane, or one first looked up mid-turn — or dead, its
    /// Codex killed mid-turn. `codex resume` does not close a dead one
    /// (0.173 writes nothing for it, then the next turn's `task_started`),
    /// so it is told running only once a line of it is appended, or at
    /// once if the file says when it was written
    /// ([`RolloutTail::running_if_written_since`]). That takes reading the
    /// whole file, once per pane.
    pub fn at_end(path: PathBuf) -> Self {
        let bytes = std::fs::read(&path).unwrap_or_default();
        let whole = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        let mut tail = Self { offset: whole as u64, ..Self::from_start(path) };
        let marks = |line: &[u8], word: &[u8]| line.windows(word.len()).any(|w| w == word);
        for line in bytes[..whole].split(|&b| b == b'\n') {
            if !marks(line, b"task_") && !marks(line, b"turn_aborted") {
                continue;
            }
            let Ok(entry) = serde_json::from_slice::<Value>(line) else { continue };
            let p = &entry["payload"];
            if entry["type"] != "event_msg" {
                continue;
            }
            match p["type"].as_str() {
                Some("task_started") => (tail.open, tail.current) = (true, text(&p["turn_id"])),
                Some("task_complete" | "turn_aborted") => tail.open = false,
                _ => {}
            }
        }
        tail
    }

    /// From the start of `path`: a session that began while its pane was
    /// followed, whose every turn is new work.
    pub fn from_start(path: PathBuf) -> Self {
        Self { path, offset: 0, ended: HashSet::new(), started: HashSet::new(), current: None, open: false, running: false }
    }

    /// Takes the open turn for a running one when the rollout was last
    /// written at or after `since`, when its Codex process began.
    /// A Codex writes nothing between a turn's prompt and its answer, so a
    /// running turn found open gives no line to confirm it until its end;
    /// but written since its process was there, it is that process's. A
    /// dead turn was written by a Codex killed before this one started,
    /// and `codex resume` writes nothing until the next turn (0.173: the
    /// file's time stays that of the kill). Written before (a turn already
    /// running when Mirador came back to a held Codex), or no `since`
    /// (Windows, which sees no process), the open turn waits for a line of
    /// it, as before.
    pub fn running_if_written_since(mut self, since: Option<std::time::SystemTime>) -> Self {
        let written = std::fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        if self.open && since.zip(written).is_some_and(|(since, written)| written >= since) {
            (self.open, self.running) = (false, true);
        }
        self
    }

    /// The turns that ended in what was appended since the last read.
    /// Reads the same lines as [`Self::events`], so a tail is read one way.
    pub fn read(&mut self) -> Vec<TurnEnd> {
        self.events()
            .into_iter()
            .filter_map(|e| match e {
                RolloutEvent::Ended { end, .. } => Some(end),
                RolloutEvent::Started { .. } | RolloutEvent::Running { .. } => None,
            })
            .collect()
    }

    /// The turns that started or ended in what was appended since the last
    /// read, in the order written, after an open turn taken for a running
    /// one. A file that shrank was rewritten: it is followed from its new
    /// end.
    pub fn events(&mut self) -> Vec<RolloutEvent> {
        let mut events = Vec::new();
        if std::mem::take(&mut self.running) {
            events.push(RolloutEvent::Running { turn: self.current.clone() });
        }
        events.extend(self.appended());
        events
    }

    /// [`RolloutTail::events`] in what was appended since the last read.
    fn appended(&mut self) -> Vec<RolloutEvent> {
        let Ok(mut file) = std::fs::File::open(&self.path) else { return Vec::new() };
        let len = file.metadata().map_or(0, |m| m.len());
        if len <= self.offset {
            self.offset = len;
            return Vec::new();
        }
        let mut bytes = Vec::new();
        if file.seek(SeekFrom::Start(self.offset)).is_err() || file.take(len - self.offset).read_to_end(&mut bytes).is_err() {
            return Vec::new();
        }
        let (events, used) = self.turn_events(&bytes);
        self.offset += used;
        events
    }

    /// The turn starts and ends in `bytes`, appended at the offset, and
    /// how many of them were whole lines: a line still being written waits
    /// for the next read. A `task_complete` is a turn done; a
    /// `turn_aborted` (an interrupted turn) is one too, its agent waiting
    /// for its next prompt. A start is told on its turn's first user
    /// message, not its `task_started`, which carries no prompt.
    fn turn_events(&mut self, bytes: &[u8]) -> (Vec<RolloutEvent>, u64) {
        let whole = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        let mut events = Vec::new();
        for line in bytes[..whole].split(|&b| b == b'\n') {
            let Ok(entry) = serde_json::from_slice::<Value>(line) else { continue };
            let p = &entry["payload"];
            if self.open {
                self.open_turn_goes_on(&entry, &mut events);
            }
            if entry["type"] != "event_msg" {
                continue;
            }
            // Bounded: turn ids are not reused, so forgetting old ones
            // only matters for a turn told twice across that.
            for seen in [&mut self.ended, &mut self.started] {
                if seen.len() > 1024 {
                    seen.clear();
                }
            }
            let turn = text(&p["turn_id"]);
            match p["type"].as_str() {
                Some("task_started") => self.current = turn,
                Some("user_message") => {
                    let prompt = text(&p["message"]);
                    self.start(turn.or_else(|| self.current.clone()), prompt, &mut events);
                }
                Some("item_completed") if p["item"]["type"] == "UserMessage" => {
                    let said: Vec<&str> =
                        p["item"]["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect();
                    self.start(turn, Some(said.join("\n")), &mut events);
                }
                Some("task_complete" | "turn_aborted") => {
                    let turn = turn.filter(|t| !t.is_empty());
                    if turn.as_ref().is_none_or(|t| self.ended.insert(t.clone())) {
                        events.push(RolloutEvent::Ended { end: TurnEnd::Done, turn });
                    }
                }
                _ => {}
            }
        }
        (events, whole as u64)
    }

    /// Tells the turn left open where following began running, on the
    /// first line appended to it: one naming it, or a response item, which
    /// only a turn writes. A `task_started` first is the next turn, the
    /// open one dead.
    fn open_turn_goes_on(&mut self, entry: &Value, events: &mut Vec<RolloutEvent>) {
        let p = &entry["payload"];
        if entry["type"] == "event_msg" && p["type"] == "task_started" {
            self.open = false;
        } else if entry["type"] == "response_item" || (self.current.is_some() && text(&p["turn_id"]) == self.current) {
            self.open = false;
            events.push(RolloutEvent::Running { turn: self.current.clone() });
        }
    }

    /// Whether a turn was open where following began and no line of it
    /// has come since: running or dead, the rollout cannot tell yet. A
    /// real Codex writes nothing between a turn's prompt and its answer,
    /// so a turn found running says so only at its end; until then the
    /// pane's screen says whether it works.
    pub fn open_turn_unconfirmed(&self) -> bool {
        self.open
    }

    /// Whether a notify naming `turn` as ended is about the turn this
    /// tail last saw start: one naming an older turn comes late, after
    /// the next one started (a `codex queue` message runs at once), and
    /// must not make that one idle. A notify naming no turn, or a tail
    /// that saw none start, cannot tell: it counts.
    pub fn notify_is_current(&self, turn: Option<&str>) -> bool {
        match (self.current.as_deref(), turn) {
            (Some(current), Some(turn)) => current == turn,
            _ => true,
        }
    }

    /// Tells `turn`'s start on its first prompt; a later user message in
    /// the same turn (a steer) is not a turn of its own.
    fn start(&mut self, turn: Option<String>, prompt: Option<String>, events: &mut Vec<RolloutEvent>) {
        let Some(prompt) = prompt.filter(|p| !p.is_empty()) else { return };
        if turn.as_ref().is_none_or(|turn| self.started.insert(turn.clone())) {
            events.push(RolloutEvent::Started { prompt, turn });
        }
    }
}

/// Whether a pane's rollout `path` is followed from its start rather than
/// its end, `before` being the one the pane followed until now. A pane's
/// first is history up to now; a newer one after it (`/new`) began while
/// the pane was followed, so a turn it ended before Mirador noticed is
/// still new. One no newer (`codex resume` reopening an old session) is
/// history again.
pub fn follow_from_start(before: Option<&Path>, path: &Path) -> bool {
    before.is_some_and(|before| path.file_name() > before.file_name())
}

/// The rollout among a process's open files: the one `rollout-*.jsonl`
/// under a `sessions` directory, else how many there were. None, or more
/// than one — a Codex that started another, or one thread per agent of a
/// multi-agent session — names none: no trail is better than another
/// agent's.
pub fn rollout_of(open: &[PathBuf]) -> Result<PathBuf, usize> {
    let mut found: Vec<&PathBuf> = open.iter().filter(|p| is_rollout(p)).collect();
    found.sort();
    found.dedup();
    match found.as_slice() {
        [one] => Ok((*one).clone()),
        _ => Err(found.len()),
    }
}

fn is_rollout(p: &Path) -> bool {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    name.starts_with("rollout-") && name.ends_with(".jsonl") && sessions_of(p).is_some()
}

/// The thread id a rollout is named after, whichever of its names Codex
/// gave it ([`rollout_thread`]): what `codex resume` takes.
pub fn rollout_id(rollout: &Path) -> Option<String> {
    rollout_thread(rollout.file_name()?.to_str()?)
}

/// `id` as a Codex thread id, lowercased: a UUID, and nothing else.
pub fn thread_id(id: &str) -> Option<String> {
    let groups: Vec<&str> = id.split('-').collect();
    let shape = groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12]);
    (shape && groups.iter().all(|g| g.chars().all(|c| c.is_ascii_hexdigit()))).then(|| id.to_ascii_lowercase())
}

/// The thread a Codex `notify` payload is about: the JSON Codex appends
/// to the notify program's arguments after each turn,
/// `{"type":"agent-turn-complete","thread-id":"<uuid>",…}` (codex-rs
/// `hooks/src/legacy_notify.rs`). None for anything else.
pub fn notify_thread(payload: &str) -> Option<String> {
    let json: serde_json::Value = serde_json::from_str(payload).ok()?;
    thread_id(json["thread-id"].as_str()?)
}

/// What the agent last said in the turn a Codex `notify` payload ends
/// (its `last-assistant-message`). None when it said nothing.
pub fn notify_last_message(payload: &str) -> Option<String> {
    let json: serde_json::Value = serde_json::from_str(payload).ok()?;
    json["last-assistant-message"].as_str().filter(|m| !m.trim().is_empty()).map(String::from)
}

/// The turn a Codex `notify` payload ends (its `turn-id`).
pub fn notify_turn(payload: &str) -> Option<String> {
    let json: serde_json::Value = serde_json::from_str(payload).ok()?;
    json["turn-id"].as_str().filter(|t| !t.is_empty()).map(String::from)
}

/// The user messages of the turn a Codex `notify` payload ends (its
/// `input-messages`): the prompt it ran on, and any message added while it
/// ran. Empty when there are none or the payload is not one.
pub fn notify_input_messages(payload: &str) -> Vec<String> {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(payload) else { return Vec::new() };
    json["input-messages"].as_array().into_iter().flatten().filter_map(|m| m.as_str()).map(String::from).collect()
}

/// The `sessions` directory a rollout is in.
pub fn sessions_of(rollout: &Path) -> Option<&Path> {
    rollout.ancestors().find(|a| a.file_name().is_some_and(|n| n == "sessions"))
}

/// The newest rollout under `sessions` (`YYYY/MM/DD/rollout-<time>-…`):
/// the last file of the last day. Names sort by when they were started,
/// so this is a few directory reads, not a walk.
pub fn newest_rollout(sessions: &Path) -> Option<PathBuf> {
    let last = |dir: &Path, dirs: bool| {
        std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| if dirs { p.is_dir() } else { is_rollout(p) })
            .max_by(|a, b| a.file_name().cmp(&b.file_name()))
    };
    let day = last(&last(&last(sessions, true)?, true)?, true)?;
    last(&day, false)
}

/// Whether Codex is known to have lost the thread `id` under its home
/// `codex_home`: it has a `sessions` directory, and no rollout named
/// after the thread in its `YYYY/MM/DD/`, as written or as Codex
/// compresses an old one (`….jsonl.zst`). `codex resume` of such a
/// thread exits with "No saved session found". A home with no `sessions`
/// at all may simply not be the one the pane's Codex uses, so it tells
/// nothing.
pub fn thread_gone(codex_home: &Path, id: &str) -> bool {
    let sessions = codex_home.join("sessions");
    thread_id(id).is_some() && sessions.is_dir() && !thread_saved(&sessions, id)
}

/// Whether Codex has saved the thread `id` under `sessions`: a plain file
/// in one of its `YYYY/MM/DD/` whose name is a rollout of that thread
/// ([`rollout_thread`]). Only names are read, never a file; a folder
/// that cannot be read is no evidence of it. Every day is looked in, not
/// only the days around when the thread began: a later rollout of a
/// thread (`…_<rollout>.jsonl`) is filed under its own day.
pub fn thread_saved(sessions: &Path, id: &str) -> bool {
    let Some(id) = thread_id(id) else { return false };
    day_dirs(sessions).flat_map(entries).any(|p| {
        p.file_name().and_then(|n| n.to_str()).and_then(rollout_thread).as_deref() == Some(id.as_str()) && p.is_file()
    })
}

/// The thread a rollout file is named after, lowercased: as Codex writes
/// one (`rollout-<time>-<thread>.jsonl`), compresses an old one
/// (`….jsonl.zst`), or, since 0.172, names one of several of a thread
/// (`rollout-<time>-<thread>_<rollout>.jsonl`). None for any other name.
pub fn rollout_thread(name: &str) -> Option<String> {
    let stem = name.strip_prefix("rollout-")?;
    let stem = stem.strip_suffix(".jsonl.zst").or_else(|| stem.strip_suffix(".jsonl"))?;
    // Neither the time nor a thread id holds a `_`.
    let stem = stem.split_once('_').map_or(stem, |(before, _)| before);
    thread_id(stem.get(stem.len().checked_sub(36)?..)?)
}

/// What is in `dir`, unsorted; nothing for a directory that cannot be read.
fn entries(dir: PathBuf) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
}

/// The day directories under `sessions` (`YYYY/MM/DD`).
fn day_dirs(sessions: &Path) -> impl Iterator<Item = PathBuf> {
    let dirs = |dir: PathBuf| entries(dir).filter(|p| p.is_dir());
    dirs(sessions.to_path_buf()).flat_map(dirs).flat_map(dirs)
}

/// The rollout of the Codex thread `id` under `codex_home`, in any day:
/// where no process's open files can be listed (Windows), how a Codex
/// whose thread is known — from its notify, or the one a restored pane
/// resumes — is found. A compressed one (`.zst`) is no file to follow.
pub fn rollout_by_thread(codex_home: &Path, id: &str) -> Option<PathBuf> {
    let id = thread_id(id)?;
    day_dirs(&codex_home.join("sessions"))
        .flat_map(entries)
        .find(|p| is_rollout(p) && rollout_id(p).as_deref() == Some(id.as_str()))
}

/// A Codex's rollout as last found: for the process `pid`, when `newest`
/// was the newest rollout there was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownRollout {
    pub pid: u32,
    pub path: PathBuf,
    pub newest: Option<PathBuf>,
    /// The thread its notify named when it was last looked up.
    pub looked_for: Option<String>,
}

/// Whether the Codex at `pid` must be asked again which rollout it holds,
/// `newest` being the newest rollout now and `thread` the one its notify
/// last named. A different process, surely; the same one, only when a
/// rollout has started since the last look — `/new` starts one in the
/// same process; any Codex starting one (a teammate) costs one look, then
/// counts as seen — or when its notify names a thread the rollout is not
/// of: `codex resume` of an older thread in the same process starts no
/// new rollout. Once for each thread named: a look that cannot find it
/// (two rollouts open, a sub-agent's thread) is not made every tick.
pub fn needs_lookup(known: Option<&KnownRollout>, pid: u32, newest: Option<&Path>, thread: Option<&str>) -> bool {
    let Some(known) = known else { return true };
    let moved = thread.is_some_and(|t| rollout_id(&known.path).as_deref() != Some(t) && known.looked_for.as_deref() != Some(t));
    known.pid != pid || moved || newest.and_then(Path::file_name) > known.newest.as_deref().and_then(Path::file_name)
}

/// The rollout the Codex at `pid` is writing. Codex keeps it open for as
/// long as the session runs, so the file is named by the process itself,
/// not guessed from a directory and a start time; the native binary that
/// holds it runs beneath the npm wrapper, hence the whole tree.
#[cfg(unix)]
pub fn open_rollout(pid: u32) -> Result<PathBuf, usize> {
    use crate::ports::{process_children, process_tree};
    let pids: Vec<String> = process_tree(pid, &process_children()).iter().map(u32::to_string).collect();
    let Ok(output) = crate::proc::command("lsof").args(["-nP", "-Fn", "-p", &pids.join(",")]).output() else {
        return Err(0);
    };
    let open: Vec<PathBuf> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|l| l.strip_prefix('n'))
        .map(PathBuf::from)
        .collect();
    rollout_of(&open)
}

/// Windows has no cheap way to list another process's open files.
#[cfg(not(unix))]
pub fn open_rollout(_pid: u32) -> Result<PathBuf, usize> {
    Err(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rollout's lines in Codex 0.163's shapes, scrubbed: one turn, a
    /// command, a shell call, and two token counts (the first with no info).
    const ROLLOUT: &str = include_str!("../fixtures/codex-rollout.jsonl");

    fn stats<'a>(lines: impl Iterator<Item = &'a str>) -> TranscriptSummary {
        let mut stats = CodexStats::default();
        lines.for_each(|line| stats.feed(line));
        stats.summary()
    }

    #[test]
    fn a_rollout_is_named_after_its_thread() {
        let dir = std::env::temp_dir().join("sessions/2026/10/23");
        let id = "01a16910-50d2-7590-8de0-5e5e7b78b19c";
        assert_eq!(rollout_id(&dir.join(format!("rollout-2026-10-23T16-00-39-{id}.jsonl"))).as_deref(), Some(id));
        assert_eq!(rollout_id(&dir.join("rollout-2026-10-23T16-00-39.jsonl")), None);
        assert_eq!(rollout_id(&dir.join("rollout-2026-10-23T16-00-39-01a16910-50d2-7590-8de0-5e5e7b78b19z.jsonl")), None);
        assert_eq!(rollout_id(&dir.join(format!("notes-{id}.jsonl"))), None);
        assert_eq!(rollout_id(&dir.join("rollout-é.jsonl")), None);
    }

    #[test]
    fn a_notify_payload_names_its_thread() {
        // As codex-rs `legacy_notify.rs` writes it.
        let payload = r#"{"type":"agent-turn-complete","thread-id":"B5F6C1C2-1111-2222-3333-444455556666","turn-id":"12345","cwd":"/Users/example/project","client":"codex-tui","input-messages":["Rename foo"],"last-assistant-message":"Done."}"#;
        assert_eq!(notify_thread(payload).as_deref(), Some("b5f6c1c2-1111-2222-3333-444455556666"));
        assert_eq!(notify_thread(r#"{"type":"agent-turn-complete","turn-id":"1"}"#), None, "no thread");
        assert_eq!(notify_last_message(payload).as_deref(), Some("Done."));
        assert_eq!(notify_input_messages(payload), ["Rename foo"]);
        assert_eq!(notify_turn(payload).as_deref(), Some("12345"));
        assert_eq!(notify_turn(r#"{"type":"agent-turn-complete"}"#), None);
        // A queued message, header and all, then one added mid-turn.
        let two = r#"{"type":"agent-turn-complete","input-messages":["[message from planner, via mira agent send]\nGo","and faster"]}"#;
        assert_eq!(notify_input_messages(two), ["[message from planner, via mira agent send]\nGo", "and faster"]);
        assert!(notify_input_messages(r#"{"type":"agent-turn-complete","input-messages":null}"#).is_empty());
        assert!(notify_input_messages("not json").is_empty());
        assert_eq!(notify_last_message(r#"{"type":"agent-turn-complete","last-assistant-message":null}"#), None);
        assert_eq!(notify_thread(r#"{"thread-id":"abc; rm -rf ~"}"#), None, "not a thread id");
        assert_eq!(notify_thread(r#"{"thread_id":"b5f6c1c2-1111-2222-3333-444455556666"}"#), None, "not Codex's spelling");
        assert_eq!(notify_thread("not json"), None);
        assert_eq!(notify_thread(""), None);
    }

    #[test]
    fn a_codex_command_is_a_run_and_its_shell_call_too() {
        let mut trail = CodexTrail::default();
        ROLLOUT.lines().for_each(|l| trail.feed(l));
        let kinds: Vec<(&str, cmux_protocol::ActionKind)> =
            trail.turns()[0].actions.iter().map(|a| (a.tool.as_str(), a.kind)).collect();
        assert_eq!(
            kinds,
            [("CommandExecution", cmux_protocol::ActionKind::Run), ("shell", cmux_protocol::ActionKind::Run)]
        );
    }

    #[test]
    fn a_rollout_adds_up_to_codexs_own_counts() {
        let summary = stats(ROLLOUT.lines());
        assert_eq!(summary.model.as_deref(), Some("gpt-6-luna"));
        // Fresh: 37738 input less 23424 cached, plus 242 output.
        assert_eq!(summary.tokens, 37738 - 23424 + 242);
        // The last call's input, cached and not.
        assert_eq!(summary.context, 21087);
        assert_eq!(summary.context_window, Some(258_400));
        // The command and the shell call; not `exec`, the wrapper.
        assert_eq!(summary.tool_calls, 2);
        assert_eq!(summary.tasks, None);
        assert_eq!(summary.started_ms, parse_timestamp("2026-10-26T20:00:30.000Z"));
        assert_eq!(summary.last_ms, parse_timestamp("2026-10-26T20:00:40.000Z"));
    }

    #[test]
    fn a_rollout_with_no_token_count_yet_counts_nothing() {
        let summary = stats(ROLLOUT.lines().filter(|l| !l.contains("token_count")));
        assert_eq!(summary.model.as_deref(), Some("gpt-6-luna"));
        assert_eq!((summary.tokens, summary.context), (0, 0));
        // Not a Claude model, so the table has no window for it either.
        assert_eq!(summary.context_window, None);
    }

    fn trail(lines: &[String]) -> Vec<TrailTurn> {
        let mut trail = CodexTrail::default();
        for line in lines {
            trail.feed(line);
        }
        trail.turns
    }

    fn line(at: &str, kind: &str, payload: &str) -> String {
        format!(r#"{{"timestamp":"2026-10-25T10:00:{at}.000Z","type":"{kind}","payload":{payload}}}"#)
    }

    fn started(turn: &str, at: &str) -> String {
        line(at, "event_msg", &format!(r#"{{"type":"task_started","turn_id":"{turn}","started_at":1792922400}}"#))
    }

    fn complete(turn: &str, at: &str) -> String {
        line(at, "event_msg", &format!(r#"{{"type":"task_complete","turn_id":"{turn}","duration_ms":9000}}"#))
    }

    fn said(turn: &str, text: &str, at: &str) -> String {
        line(at, "event_msg", &format!(r#"{{"type":"item_completed","turn_id":"{turn}","item":{{"type":"UserMessage","id":"u-{turn}","content":[{{"type":"text","text":"{text}"}}]}}}}"#))
    }

    fn item(turn: &str, item: &str, from_ms: u64, to_ms: u64) -> String {
        line("05", "event_msg", &format!(r#"{{"type":"item_completed","turn_id":"{turn}","item":{item},"started_at_ms":{from_ms},"completed_at_ms":{to_ms}}}"#))
    }

    fn command(id: &str, script: &str, exit: i32, output: &str) -> String {
        let status = if exit == 0 { "completed" } else { "failed" };
        format!(r#"{{"type":"CommandExecution","id":"{id}","command":["/bin/zsh","-lc","{script}"],"cwd":"/w","status":"{status}","aggregated_output":"{output}","exit_code":{exit},"duration":{{"secs":1,"nanos":0}}}}"#)
    }

    #[test]
    fn reads_turns_and_the_items_done_in_them() {
        let t0 = 1_792_922_400_000;
        let turns = trail(&[
            line("00", "session_meta", r#"{"id":"s","cwd":"/w","cli_version":"0.163.0"}"#),
            started("A", "00"),
            said("A", r"Fix the build\nthen test", "00"),
            // The script its tools run in: a wrapper, not an action.
            line("01", "response_item", r#"{"type":"custom_tool_call","call_id":"x1","name":"exec","input":"const r = 1;","internal_chat_message_metadata_passthrough":{"turn_id":"A"}}"#),
            item("A", &command("c1", "cargo build", 101, r"error[E0425]\nmore"), t0 + 1000, t0 + 4000),
            item("A", r#"{"type":"FileChange","id":"f1","changes":{"/w/src/a.rs":{"type":"update","unified_diff":"@@"},"/w/src/b.rs":{"type":"add","content":"x"}},"status":"completed"}"#, t0 + 5000, t0 + 5100),
            item("A", r#"{"type":"Reasoning","id":"r","summary_text":[]}"#, t0, t0),
            item("A", r#"{"type":"AgentMessage","id":"m","content":[]}"#, t0, t0),
            complete("A", "09"),
            started("B", "10"),
            said("B", "Now test", "10"),
            item("B", &command("c2", "cargo test", 0, "ok"), t0 + 11_000, t0 + 12_000),
            item("B", r#"{"type":"ImageView","id":"i1","path":"/w/shot.png"}"#, t0 + 12_000, t0 + 12_000),
            item("B", r#"{"type":"Extension","id":"e1","kind":"web_search","query":"rust lsof","results":[]}"#, t0 + 12_000, t0 + 13_000),
        ]);
        assert_eq!(turns.len(), 2);
        let a = &turns[0];
        assert_eq!(a.prompt.as_deref(), Some("Fix the build…"));
        assert_eq!(a.text.as_deref(), Some("Fix the build\nthen test"));
        assert_eq!((a.started_ms, a.last_ms), (Some(t0), Some(t0 + 9000)));
        let summed: Vec<(&str, &str, ActionStatus, Option<i32>)> = a
            .actions
            .iter()
            .map(|x| (x.tool.as_str(), x.summary.as_str(), x.status, x.exit_code))
            .collect();
        assert_eq!(
            summed,
            [
                ("CommandExecution", "cargo build", ActionStatus::Error, Some(101)),
                ("FileChange", "/w/src/a.rs, /w/src/b.rs", ActionStatus::Ok, None),
            ]
        );
        let durations: Vec<Option<u64>> = a.actions.iter().map(|x| x.duration_ms).collect();
        assert_eq!(durations, [Some(3000), Some(100)]);
        assert_eq!(a.actions[0].output, "error[E0425]\nmore");
        let b: Vec<(&str, &str)> = turns[1].actions.iter().map(|x| (x.tool.as_str(), x.summary.as_str())).collect();
        assert_eq!(b, [("CommandExecution", "cargo test"), ("ImageView", "/w/shot.png"), ("Extension", "rust lsof")]);
        let kinds: Vec<cmux_protocol::ActionKind> = turns[1].actions.iter().map(|x| x.kind).collect();
        use cmux_protocol::ActionKind::{Read, Run};
        assert_eq!(kinds, [Run, Read, Read], "an image viewed and a web search are reads");
        assert_eq!(turns[1].prompt.as_deref(), Some("Now test"));
    }

    #[test]
    fn pairs_calls_with_their_output_by_call_id() {
        let patch = r"*** Begin Patch\n*** Update File: src/a.rs\n@@\n-a\n+b\n*** Add File: src/c.rs\n+c\n*** End Patch";
        let turns = trail(&[
            started("A", "00"),
            line("00", "event_msg", r#"{"type":"user_message","message":"Patch it"}"#),
            line("01", "response_item", r#"{"type":"function_call","call_id":"s1","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"make\"]}"}"#),
            line("02", "response_item", &format!(r#"{{"type":"custom_tool_call","call_id":"p1","name":"apply_patch","input":"{patch}"}}"#)),
            line("03", "response_item", r#"{"type":"function_call","call_id":"e1","name":"exec_command","arguments":"{\"cmd\":\"ls -la\"}"}"#),
            line("04", "response_item", r#"{"type":"function_call","call_id":"w1","name":"wait","arguments":"{\"cell_id\":\"1\"}"}"#),
            line("05", "response_item", r#"{"type":"function_call","call_id":"q1","name":"view_image","arguments":"{\"path\":\"/w/a.png\"}"}"#),
            line("06", "response_item", r#"{"type":"function_call_output","call_id":"s1","output":"{\"output\":\"make: *** Error 2\",\"metadata\":{\"exit_code\":2,\"duration_seconds\":0.5}}"}"#),
            line("07", "response_item", r#"{"type":"custom_tool_call_output","call_id":"p1","output":[{"type":"input_text","text":"Success. Updated the following files"}]}"#),
            line("08", "response_item", r#"{"type":"function_call_output","call_id":"e1","output":"Process exited with code 0\nOutput:\ntotal 0"}"#),
            line("09", "response_item", r#"{"type":"function_call_output","call_id":"nobody","output":"orphan"}"#),
        ]);
        let summed: Vec<(&str, &str, ActionStatus, Option<i32>)> = turns[0]
            .actions
            .iter()
            .map(|x| (x.tool.as_str(), x.summary.as_str(), x.status, x.exit_code))
            .collect();
        assert_eq!(
            summed,
            [
                ("shell", "make", ActionStatus::Error, Some(2)),
                ("apply_patch", "src/a.rs, src/c.rs", ActionStatus::Ok, None),
                ("exec_command", "ls -la", ActionStatus::Ok, Some(0)),
                ("view_image", "view_image: /w/a.png", ActionStatus::Running, None),
            ]
        );
        assert_eq!(turns[0].prompt.as_deref(), Some("Patch it"));
        use cmux_protocol::ActionKind::{Edit, Read, Run};
        let kinds: Vec<cmux_protocol::ActionKind> = turns[0].actions.iter().map(|x| x.kind).collect();
        assert_eq!(kinds, [Run, Edit, Run, Read], "view_image is a read");
        assert_eq!(turns[0].actions[0].output, "make: *** Error 2");
        assert_eq!(turns[0].actions[0].duration_ms, Some(5000));
    }

    #[test]
    fn a_turn_that_ends_leaves_no_call_running() {
        let turns = trail(&[
            started("A", "00"),
            line("01", "response_item", r#"{"type":"function_call","call_id":"s1","name":"shell","arguments":"{\"command\":\"sleep 99\"}","internal_chat_message_metadata_passthrough":{"turn_id":"A"}}"#),
            line("02", "event_msg", r#"{"type":"turn_aborted","turn_id":"A","reason":"interrupted"}"#),
            started("B", "03"),
            line("04", "response_item", r#"{"type":"function_call","call_id":"s2","name":"shell","arguments":"{\"command\":\"make\"}","internal_chat_message_metadata_passthrough":{"turn_id":"B"}}"#),
        ]);
        assert_eq!(turns[0].actions[0].status, ActionStatus::Interrupted);
        assert_eq!(turns[0].last_ms, Some(1_792_922_402_000));
        assert_eq!(turns[1].actions[0].status, ActionStatus::Running);
    }

    #[test]
    fn skips_what_does_not_parse() {
        let turns = trail(&[
            String::new(),
            "{".into(),
            "null".into(),
            r#"{"type":"event_msg"}"#.into(),
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution"}}}"#.into(),
            r#"{"type":"response_item","payload":{"type":"function_call","name":"shell"}}"#.into(),
            r#"{"type":"event_msg","payload":{"type":"task_complete","turn_id":"none"}}"#.into(),
        ]);
        assert!(turns.is_empty());
    }

    #[test]
    fn reads_one_action_in_full_from_the_rollout() {
        let dir = std::env::temp_dir().join(format!("mira-codex-trail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rollout-1.jsonl");
        let many: String = (1..=40).map(|n| format!("{n}\\n")).collect();
        let lines = [
            started("A", "00"),
            item("A", &command("c1", "seq 40", 0, &many), 0, 10),
            line("02", "response_item", r#"{"type":"function_call","call_id":"s1","name":"shell","arguments":"{\"command\":\"false\"}"}"#),
            line("03", "response_item", r#"{"type":"function_call_output","call_id":"s1","output":"Process exited with code 1\nOutput:\n"}"#),
            line("04", "response_item", r#"{"type":"function_call","call_id":"s2","name":"shell","arguments":"{\"command\":\"sleep 9\"}"}"#),
        ];
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();

        let c1 = action_detail(&path, "c1").unwrap();
        assert_eq!((c1.tool.as_str(), c1.is_error), ("CommandExecution", false));
        assert_eq!(c1.output.as_deref().map(|o| o.lines().count()), Some(40));
        assert!(c1.input.contains("seq 40") && !c1.input.contains("aggregated_output"));
        let s1 = action_detail(&path, "s1").unwrap();
        assert_eq!((s1.input.as_str(), s1.is_error), ("{\n  \"command\": \"false\"\n}", true));
        assert_eq!(action_detail(&path, "s2").unwrap().output, None);
        assert_eq!(action_detail(&path, "zzz"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_item_with_an_error_failed_in_the_trail_and_its_detail() {
        let dir = std::env::temp_dir().join(format!("mira-codex-error-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rollout-1.jsonl");
        // Completed, no exit code, but an error.
        let mcp = r#"{"type":"McpToolCall","id":"m1","server":"docs","tool":"read","status":"completed","error":{"message":"not found"}}"#;
        let lines = [started("A", "00"), item("A", mcp, 0, 10)];
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();

        let turns = trail(&lines);
        assert_eq!(turns[0].actions[0].status, ActionStatus::Error);
        assert!(action_detail(&path, "m1").unwrap().is_error);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn looks_again_only_when_a_rollout_may_have_changed() {
        let day = std::env::temp_dir().join(".codex/sessions/2026/10/25");
        let mine = day.join("rollout-2026-10-25T10-00-00-a.jsonl");
        let later = day.join("rollout-2026-10-25T11-00-00-b.jsonl");
        let known = KnownRollout { pid: 7, path: mine.clone(), newest: Some(mine.clone()), looked_for: None };
        // Never looked, or another process: look.
        assert!(needs_lookup(None, 7, Some(&mine), None));
        assert!(needs_lookup(Some(&known), 8, Some(&mine), None));
        // The same process, nothing newer: what was found holds.
        assert!(!needs_lookup(Some(&known), 7, Some(&mine), None));
        assert!(!needs_lookup(Some(&known), 7, None, None));
        // The same process, a rollout started since (its `/new`, or a
        // teammate's): look, once.
        assert!(needs_lookup(Some(&known), 7, Some(&later), None));
        let seen = KnownRollout { newest: Some(later.clone()), ..known.clone() };
        assert!(!needs_lookup(Some(&seen), 7, Some(&later), None));

        // Its notify names the thread it holds: nothing to do.
        let (a, b) = ("019c812d-9d49-7f22-b906-a49fe4e0649a", "019c812d-9d49-7f22-b906-a49fe4e0649b");
        let mine = day.join(format!("rollout-2026-10-25T10-00-00-{a}.jsonl"));
        let known = KnownRollout { pid: 7, path: mine.clone(), newest: Some(mine.clone()), looked_for: None };
        assert!(!needs_lookup(Some(&known), 7, Some(&mine), Some(a)));
        // Another thread, in the same process with no newer rollout (a
        // `codex resume` of an older one): look.
        assert!(needs_lookup(Some(&known), 7, Some(&mine), Some(b)));
        // Looked for it and still holding `a` (two open, a sub-agent's
        // thread): not again for the same thread, but for the next.
        let looked = KnownRollout { looked_for: Some(b.into()), ..known };
        assert!(!needs_lookup(Some(&looked), 7, Some(&mine), Some(b)));
        assert!(needs_lookup(Some(&looked), 7, Some(&mine), Some("019c812d-9d49-7f22-b906-a49fe4e0649c")));
    }

    #[test]
    fn finds_a_thread_s_rollout_in_any_day() {
        let thread = "019c812d-9d49-7f22-b906-a49fe4e06491";
        let other = "019c812d-9d49-7f22-b906-a49fe4e06492";
        // A restored pane resumes a thread begun days ago: its rollout is
        // in that day's directory, older than today's.
        let home = std::env::temp_dir().join(format!("mira-by-thread-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        for (day, id) in [("2026/10/20", thread), ("2026/10/25", other)] {
            let dir = home.join("sessions").join(day);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("rollout-{}T09-00-00-{id}.jsonl", day.replace('/', "-"))), "{}\n").unwrap();
        }
        let found = rollout_by_thread(&home, thread).unwrap();
        assert_eq!(rollout_id(&found).as_deref(), Some(thread));
        assert!(found.starts_with(home.join("sessions/2026/10/20")));
        assert_eq!(rollout_by_thread(&home, "019c812d-9d49-7f22-b906-a49fe4e06499"), None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn finds_the_newest_rollout_by_its_day_and_name() {
        let sessions = std::env::temp_dir().join(format!("mira-newest-{}/sessions", std::process::id()));
        let _ = std::fs::remove_dir_all(&sessions);
        let touch = |rel: &str| {
            let p = sessions.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "").unwrap();
            p
        };
        assert_eq!(newest_rollout(&sessions), None);
        touch("2026/09/30/rollout-2026-09-30T23-00-00-a.jsonl");
        touch("2026/10/24/rollout-2026-10-24T09-00-00-b.jsonl");
        let newest = touch("2026/10/24/rollout-2026-10-24T18-00-00-c.jsonl");
        touch("2026/10/24/notes.txt");
        assert_eq!(newest_rollout(&sessions), Some(newest.clone()));
        assert_eq!(sessions_of(&newest), Some(sessions.as_path()));
        let _ = std::fs::remove_dir_all(sessions.parent().unwrap());
    }

    #[test]
    fn reads_the_thread_from_every_rollout_name() {
        let thread = "01a230aa-2cc5-7ce1-8596-f1d59df7d66c";
        for name in [
            format!("rollout-2026-12-01T09-13-08-{thread}.jsonl"),
            format!("rollout-2026-12-01T09-13-08-{thread}.jsonl.zst"),
            format!("rollout-2026-12-01T09-13-08-{thread}_01a2320b-55dc-7813-8ab9-8e9653bade75.jsonl"),
            format!("rollout-2026-12-01T09-13-08-{thread}_01a2320b-55dc-7813-8ab9-8e9653bade75.jsonl.zst"),
            format!("rollout-2026-12-01T09-13-08-{}.jsonl", thread.to_uppercase()),
        ] {
            assert_eq!(rollout_thread(&name).as_deref(), Some(thread), "{name}");
        }
        for name in [
            format!("notes-{thread}.jsonl"),
            format!("rollout-2026-12-01T09-13-08-{thread}.json"),
            format!("rollout-2026-12-01T09-13-08-{thread}.jsonl.gz"),
            "rollout-2026-12-01T09-13-08-short.jsonl".to_string(),
        ] {
            assert_eq!(rollout_thread(&name), None, "{name}");
        }
    }

    /// A thread is saved when a plain file under `sessions/YYYY/MM/DD`
    /// is one of its rollouts, under any of the names Codex gives one,
    /// in any day; nothing else is evidence of it.
    #[test]
    fn a_thread_is_saved_only_with_a_rollout_of_its_own() {
        let home = std::env::temp_dir().join(format!("mira-saved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let sessions = home.join("sessions");
        let thread = "01a230aa-2cc5-7ce1-8596-f1d59df7d66c";
        let other = "01a2320b-55dc-7813-8ab9-8e9653bade75";
        // No sessions at all.
        assert!(!thread_saved(&sessions, thread));
        let day = |date: &str| {
            let day = sessions.join(date);
            std::fs::create_dir_all(&day).unwrap();
            day
        };
        // Only another thread's rollout, and the thread named in no rollout.
        std::fs::write(day("2026/12/01").join(format!("rollout-2026-12-01T09-13-08-{other}.jsonl")), "").unwrap();
        std::fs::write(day("2026/12/01").join(format!("notes-{thread}.jsonl")), "").unwrap();
        assert!(!thread_saved(&sessions, thread));
        // The rollout's name, but a folder.
        std::fs::create_dir_all(day("2026/12/01").join(format!("rollout-2026-12-01T09-13-08-{thread}.jsonl"))).unwrap();
        assert!(!thread_saved(&sessions, thread));
        // Not a thread id at all.
        assert!(!thread_saved(&sessions, "../2026"));
        for (date, name) in [
            ("2026/12/02", format!("rollout-2026-12-02T10-00-00-{thread}.jsonl")),
            ("2026/12/03", format!("rollout-2026-12-03T10-00-00-{thread}.jsonl.zst")),
            ("2026/12/04", format!("rollout-2026-12-04T10-00-00-{thread}_{other}.jsonl")),
        ] {
            let _ = std::fs::remove_dir_all(sessions.join("2026/12/02"));
            let _ = std::fs::remove_dir_all(sessions.join("2026/12/03"));
            let _ = std::fs::remove_dir_all(sessions.join("2026/12/04"));
            std::fs::write(day(date).join(&name), "").unwrap();
            assert!(thread_saved(&sessions, thread), "{name}");
            assert!(thread_saved(&sessions, &thread.to_uppercase()), "{name}, as an upper-case id");
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn knows_when_codex_has_lost_a_thread() {
        let home = std::env::temp_dir().join(format!("mira-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let kept = "01a16910-50d2-7590-8de0-5e5e7b78b19c";
        let gone = "019a3f2e-7b1c-7d20-9e4f-0123456789ab";
        // No sessions directory: perhaps not the home the pane's Codex
        // uses, so nothing is known gone.
        assert!(!thread_gone(&home, gone));
        let day = home.join("sessions/2026/10/23");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(day.join(format!("rollout-2026-10-23T16-00-39-{kept}.jsonl")), "").unwrap();
        // Named in some other file than a rollout, and not under `sessions`.
        std::fs::write(day.join(format!("notes-{gone}.jsonl")), "").unwrap();
        let archived = home.join("archived_sessions/2026/10/23");
        std::fs::create_dir_all(&archived).unwrap();
        std::fs::write(archived.join(format!("rollout-2026-10-23T16-00-39-{gone}.jsonl")), "").unwrap();
        assert!(!thread_gone(&home, kept));
        assert!(!thread_gone(&home, &kept.to_uppercase()), "ids are matched as ids, whatever their case");
        assert!(thread_gone(&home, gone));
        // Codex compresses old rollouts, and resumes them all the same.
        let old = "019c812d-9d49-7f22-b906-a49fe4e06491";
        let old_day = home.join("sessions/2026/02/21");
        std::fs::create_dir_all(&old_day).unwrap();
        std::fs::write(old_day.join(format!("rollout-2026-02-21T18-09-36-{old}.jsonl.zst")), "").unwrap();
        assert!(!thread_gone(&home, old));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn tells_each_turn_end_once_from_where_it_began_following() {
        let dir = std::env::temp_dir().join(format!("mira-tail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rollout-1.jsonl");
        let append = |lines: &[String]| {
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).unwrap();
            std::io::Write::write_all(&mut f, (lines.join("\n") + "\n").as_bytes()).unwrap();
        };
        // A session's history, there before Mirador looked: not replayed.
        append(&[started("A", "00"), complete("A", "01")]);
        let mut tail = RolloutTail::at_end(path.clone());
        assert_eq!(tail.read(), []);

        // A turn ending now is told once, however often it is read.
        append(&[started("B", "02"), item("B", &command("c", "ls", 0, "x"), 0, 1), complete("B", "03")]);
        assert_eq!(tail.read(), [TurnEnd::Done]);
        assert_eq!(tail.read(), []);

        // Interrupted is an end too; one turn's second end is not.
        append(&[started("C", "04"), line("05", "event_msg", r#"{"type":"turn_aborted","turn_id":"C"}"#)]);
        append(&[complete("C", "06")]);
        assert_eq!(tail.read(), [TurnEnd::Done]);

        // A line still being written waits for the rest of it.
        let done = complete("D", "07");
        let (head, rest) = done.split_at(20);
        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        std::io::Write::write_all(&mut f, head.as_bytes()).unwrap();
        assert_eq!(tail.read(), []);
        std::io::Write::write_all(&mut f, format!("{rest}\n").as_bytes()).unwrap();
        assert_eq!(tail.read(), [TurnEnd::Done]);

        // Rewritten shorter: followed from its new end, nothing replayed.
        std::fs::write(&path, format!("{}\n", complete("E", "08"))).unwrap();
        assert_eq!(tail.read(), []);
        append(&[complete("F", "09")]);
        assert_eq!(tail.read(), [TurnEnd::Done]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tells_each_turn_start_once_with_its_prompt() {
        let dir = std::env::temp_dir().join(format!("mira-tail-start-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rollout-1.jsonl");
        let append = |lines: &[String]| {
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).unwrap();
            std::io::Write::write_all(&mut f, (lines.join("\n") + "\n").as_bytes()).unwrap();
        };
        let user_message = |text: &str, at: &str| line(at, "event_msg", &format!(r#"{{"type":"user_message","message":"{text}"}}"#));
        let mut tail = RolloutTail::from_start(path.clone());
        let began = |prompt: &str, turn: &str| RolloutEvent::Started { prompt: prompt.into(), turn: Some(turn.into()) };

        // Codex 0.166 writes the prompt only as an item, after the start.
        append(&[started("A", "00"), said("A", r"[message from planner, via mira agent send]\nALPHA", "01")]);
        assert_eq!(tail.events(), [began("[message from planner, via mira agent send]\nALPHA", "A")]);

        // Older ones write a `user_message` first, naming no turn: one start.
        append(&[started("B", "02"), user_message("BETA", "03"), said("B", "BETA", "04")]);
        // A steer is a second message in the same turn, not a turn.
        append(&[said("B", "faster", "05"), complete("B", "06")]);
        assert_eq!(tail.events(), [began("BETA", "B"), RolloutEvent::Ended { end: TurnEnd::Done, turn: Some("B".into()) }]);

        // `read` still tells only the ends.
        append(&[started("C", "07"), said("C", "GAMMA", "08"), complete("C", "09")]);
        assert_eq!(tail.read(), [TurnEnd::Done]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A turn found open, in the order a real Codex 0.173 writes its first
    /// turn (its `task_started`, its prompt, then nothing until the answer),
    /// is running if the rollout was written since its Codex started, and
    /// told so at once. Written before, it is a dead turn's, left by a
    /// Codex killed mid-turn: still told only on a line of it.
    #[test]
    fn an_open_turn_written_since_its_codex_started_is_running_at_once() {
        let dir = std::env::temp_dir().join(format!("mira-tail-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rollout-1.jsonl");
        let lines = [line("00", "session_meta", r#"{"id":"t"}"#), started("A", "01"), said("A", "ALPHA", "02")];
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let append = |text: String| {
            let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
            std::io::Write::write_all(&mut f, (text + "\n").as_bytes()).unwrap();
        };
        let written = std::fs::metadata(&path).unwrap().modified().unwrap();
        let hour = std::time::Duration::from_secs(3600);

        // Written by the Codex running now.
        let mut live = RolloutTail::at_end(path.clone()).running_if_written_since(Some(written - hour));
        assert!(!live.open_turn_unconfirmed());
        assert_eq!(live.events(), [RolloutEvent::Running { turn: Some("A".into()) }]);
        assert_eq!(live.events(), [], "told once");

        // Written before it started: the turn of a Codex killed mid-turn.
        let mut dead = RolloutTail::at_end(path.clone()).running_if_written_since(Some(written + hour));
        assert!(dead.open_turn_unconfirmed());
        assert_eq!(dead.events(), []);
        // No start known: as before, a line of it is waited for.
        let mut unknown = RolloutTail::at_end(path.clone()).running_if_written_since(None);
        assert!(unknown.open_turn_unconfirmed());

        // It ends as any turn does; unconfirmed, the end confirms it.
        append(complete("A", "03"));
        assert_eq!(live.events(), [RolloutEvent::Ended { end: TurnEnd::Done, turn: Some("A".into()) }]);
        assert_eq!(unknown.events(), [RolloutEvent::Running { turn: Some("A".into()) }, RolloutEvent::Ended { end: TurnEnd::Done, turn: Some("A".into()) }]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Looked up as a real Codex's first turn begins: the rollout holding
    /// its `session_meta` alone, then a `task_started` half written. The
    /// turn is not taken for one found open, and its prompt, written after,
    /// still starts it.
    #[test]
    fn a_rollout_found_as_its_first_turn_begins_tells_that_turn() {
        let dir = std::env::temp_dir().join(format!("mira-tail-first-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rollout-1.jsonl");
        let append = |text: &str| {
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).unwrap();
            std::io::Write::write_all(&mut f, text.as_bytes()).unwrap();
        };
        append(&(line("00", "session_meta", r#"{"id":"t"}"#) + "\n"));
        let mut tail = RolloutTail::at_end(path.clone());
        assert!(!tail.open_turn_unconfirmed());
        let start = started("A", "01") + "\n";
        let (half, rest) = start.split_at(start.len() / 2);
        append(half);
        assert_eq!(tail.events(), []);
        let mut late = RolloutTail::at_end(path.clone());
        assert!(!late.open_turn_unconfirmed(), "a half line is no turn");
        append(&(rest.to_string() + &said("A", "ALPHA", "02") + "\n"));
        let told = [RolloutEvent::Started { prompt: "ALPHA".into(), turn: Some("A".into()) }];
        assert_eq!(tail.events(), told);
        assert_eq!(late.events(), told);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_turn_running_when_following_begins_is_told_without_its_prompt() {
        let dir = std::env::temp_dir().join(format!("mira-tail-running-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rollout-1.jsonl");
        let append = |lines: &[String]| {
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).unwrap();
            std::io::Write::write_all(&mut f, (lines.join("\n") + "\n").as_bytes()).unwrap();
        };

        // Ended before Mirador looked: nothing running, nothing told.
        append(&[started("A", "00"), said("A", "ALPHA", "01"), complete("A", "02")]);
        assert_eq!(RolloutTail::at_end(path.clone()).events(), []);
        // Interrupted is ended too.
        append(&[started("B", "03"), line("04", "event_msg", r#"{"type":"turn_aborted","turn_id":"B"}"#)]);
        assert_eq!(RolloutTail::at_end(path.clone()).events(), []);

        // Mid-turn: told running, once, with no prompt to match a handed
        // message by, as the turn goes on; then its end as it comes.
        append(&[started("C", "05"), said("C", "GAMMA", "06")]);
        let mut tail = RolloutTail::at_end(path.clone());
        assert_eq!(tail.events(), []);
        assert!(tail.open_turn_unconfirmed(), "running or dead, the screen says");
        append(&[line("07", "response_item", r#"{"type":"message","role":"assistant"}"#), complete("C", "08")]);
        assert_eq!(
            tail.events(),
            [RolloutEvent::Running { turn: Some("C".into()) }, RolloutEvent::Ended { end: TurnEnd::Done, turn: Some("C".into()) }]
        );
        assert_eq!(tail.events(), []);
        assert!(!tail.open_turn_unconfirmed());

        // Its Codex killed mid-turn: `codex resume` leaves the turn open,
        // and writes nothing for it, then the next turn. Never running.
        append(&[started("D", "09"), said("D", "DELTA", "10")]);
        let mut tail = RolloutTail::at_end(path.clone());
        append(&[line("11", "event_msg", r#"{"type":"thread_settings_applied"}"#)]);
        assert_eq!(tail.events(), []);
        assert!(tail.open_turn_unconfirmed());
        append(&[started("E", "12"), said("E", "EPSILON", "13")]);
        assert_eq!(tail.events(), [RolloutEvent::Started { prompt: "EPSILON".into(), turn: Some("E".into()) }]);
        assert!(!tail.open_turn_unconfirmed(), "the next turn's start buries it");

        // Started, its prompt not yet written: the prompt still starts it
        // when it comes, so a message handed to it is delivered.
        append(&[complete("E", "14"), started("F", "15")]);
        let mut tail = RolloutTail::at_end(path.clone());
        append(&[said("F", "PHI", "16")]);
        assert_eq!(
            tail.events(),
            [
                RolloutEvent::Running { turn: Some("F".into()) },
                RolloutEvent::Started { prompt: "PHI".into(), turn: Some("F".into()) },
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_late_notify_does_not_end_the_turn_after_it() {
        let dir = std::env::temp_dir().join(format!("mira-tail-notify-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rollout-1.jsonl");
        std::fs::write(&path, "").unwrap();
        let mut tail = RolloutTail::at_end(path.clone());
        // No turn seen: a notify cannot be told late.
        assert!(tail.notify_is_current(Some("A")));

        let lines = [started("A", "00"), said("A", "ALPHA", "01")].join("\n") + "\n";
        std::fs::write(&path, &lines).unwrap();
        tail.events();
        assert!(tail.notify_is_current(Some("A")));
        // A's end and a queued message's turn B read together, A's notify
        // after them: it is about A, and B goes on.
        let more = [complete("A", "02"), started("B", "03")].join("\n") + "\n";
        std::fs::write(&path, lines + &more).unwrap();
        tail.events();
        assert!(!tail.notify_is_current(Some("A")));
        assert!(tail.notify_is_current(Some("B")));
        // An older Codex's notify names no turn.
        assert!(tail.notify_is_current(None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn follows_a_pane_s_new_session_from_its_start() {
        let day = std::env::temp_dir().join(".codex/sessions/2026/10/25");
        let old = day.join("rollout-2026-10-25T10-00-00-a.jsonl");
        let new = day.join("rollout-2026-10-25T11-00-00-b.jsonl");
        // First seen: its history is not logged.
        assert!(!follow_from_start(None, &old));
        // A newer one after it (`/new`): all of it is new work.
        assert!(follow_from_start(Some(&old), &new));
        // An older one reopened (`codex resume`), or the same: history.
        assert!(!follow_from_start(Some(&new), &old));
        assert!(!follow_from_start(Some(&old), &old));
    }

    #[test]
    fn names_the_rollout_only_when_there_is_one() {
        let home = std::env::temp_dir().join(".codex");
        let rollout = home.join("sessions/2026/10/25/rollout-2026-10-25T10-00-00-abc.jsonl");
        let other = home.join("sessions/2026/10/25/rollout-2026-10-25T10-00-01-def.jsonl");
        let noise = [home.join("log/codex-tui.log"), home.join("rollout-stray.jsonl"), PathBuf::from("/dev/ttys002")];
        let open = |paths: &[&PathBuf]| -> Vec<PathBuf> { noise.iter().chain(paths.iter().copied()).cloned().collect() };

        assert_eq!(rollout_of(&open(&[&rollout])), Ok(rollout.clone()));
        // The same file on two descriptors is still one.
        assert_eq!(rollout_of(&open(&[&rollout, &rollout])), Ok(rollout.clone()));
        // Two sessions held open (a Codex it started, or a thread per
        // agent): which is this pane's is not known, so none is shown.
        assert_eq!(rollout_of(&open(&[&rollout, &other])), Err(2));
        assert_eq!(rollout_of(&open(&[])), Err(0));
    }
}
