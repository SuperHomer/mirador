//! The Claude Code integration: the hooks in `~/.claude/settings.json`
//! (and every other account's config directory) that light up Mirador
//! tabs, the `/mira-diff` and `mira` skills beside them, and putting
//! `mira` on PATH. Both the CLI (`mira hooks setup`, `mira install`) and
//! the app (its first-launch offer, and the repair when the app has
//! moved) do this, so it lives here and reports what it did instead
//! of printing.
//!
//! Hooks call `mira` by its absolute path, so they work whether or not
//! `mira` is on PATH. PATH is still worth setting up — agents and both
//! skills call `mira` by name — but a hook that fires on every
//! Claude Code event must not depend on it.

use std::path::{Path, PathBuf};

/// Claude Code hook event → the `mira claude-hook` event name.
///
/// The rest only feed the agent wall's status. `UserPromptSubmit`: Claude
/// started working. `PostToolUse` and `PostToolUseFailure`: a tool ran, so
/// it went back to work after a permission prompt. `StopFailure`: the turn
/// ended on an API error, which `Stop` does not report — without it a
/// failed turn would read as working forever. The tool hooks fire on every
/// tool call, so the app answers them without looking anything up unless
/// some pane is waiting on the human. `SessionEnd`: Claude exited, so its
/// conversation is not resumed — what tells Windows, which lists no
/// processes.
const HOOK_EVENTS: &[(&str, &str)] = &[
    ("Notification", "notification"),
    ("Stop", "stop"),
    ("SessionStart", "session-start"),
    ("UserPromptSubmit", "prompt-submit"),
    ("PostToolUse", "post-tool"),
    ("PostToolUseFailure", "post-tool"),
    ("StopFailure", "stop-failure"),
    ("SessionEnd", "session-end"),
];

/// `~/.claude`, where Claude Code keeps its settings and skills.
pub fn claude_dir() -> Option<PathBuf> {
    crate::config::home_dir().map(|home| PathBuf::from(home).join(".claude"))
}

/// The command a hook runs. Quoted, because the path can hold spaces (a
/// Windows user name, say) and Claude Code hands it to a shell.
pub fn hook_command(mira: &Path, event: &str) -> String {
    format!("\"{}\" claude-hook {event}", mira.display())
}

/// Mirador's hooks, calling `mira` at `mira`: the `hooks` of a Claude Code
/// settings file, one matcher per event. What setup installs, and what an
/// agent on a remote is given in its own `--settings`.
pub fn hooks_for(mira: &Path) -> serde_json::Value {
    HOOK_EVENTS
        .iter()
        .map(|(hook_event, cli_event)| {
            let matcher = serde_json::json!({ "hooks": [{ "type": "command", "command": hook_command(mira, cli_event) }] });
            (hook_event.to_string(), serde_json::json!([matcher]))
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// True if a hook matcher entry is one we installed: by absolute path, by
/// name (`mira claude-hook`, before hooks used a path) or as the legacy
/// `cmux claude-hook`. Setup replaces any of them; remove takes them out.
fn is_our_hook(matcher: &serde_json::Value) -> bool {
    matcher["hooks"]
        .as_array()
        .map(|hs| {
            hs.iter()
                .any(|h| h["command"].as_str().unwrap_or("").contains("claude-hook"))
        })
        .unwrap_or(false)
}

/// Our hook commands currently in the settings, one per event that has one.
fn our_commands(settings: &serde_json::Value) -> Vec<String> {
    HOOK_EVENTS
        .iter()
        .filter_map(|(event, _)| {
            settings["hooks"][*event].as_array()?.iter().find_map(|m| {
                is_our_hook(m)
                    .then(|| m["hooks"][0]["command"].as_str().map(str::to_string))
                    .flatten()
            })
        })
        .collect()
}

/// The quoted executable at the start of a hook command, if it has one.
fn quoted_executable(command: &str) -> Option<PathBuf> {
    let rest = command.strip_prefix('"')?;
    Some(PathBuf::from(&rest[..rest.find('"')?]))
}

/// A hook's executable that would run. Not a verbatim `\\?\C:\…` path,
/// even one that exists: Claude Code runs hooks through Git Bash, which
/// collapses its `\\` inside the quotes and finds nothing to run (exit
/// 127). `mira hooks setup` wrote such paths on Windows before #174.
fn runnable(exe: &Path) -> bool {
    exe.exists() && !exe.to_string_lossy().starts_with(r"\\?\")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HookState {
    /// None of ours.
    Missing,
    /// Ours, and they would run — this `mira`, another existing build, or
    /// the by-name form that relies on PATH.
    Installed,
    /// Ours, but calling a `mira` that no longer exists: the app moved.
    Broken,
    /// Ours and runnable, but from a version that installed fewer events
    /// than this one does.
    Outdated,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// `~/.claude` exists: Claude Code is, or has been, used here.
    pub claude_present: bool,
    pub hooks: HookState,
}

pub fn status() -> Status {
    match claude_dir() {
        Some(dir) => status_at(&dir),
        None => Status {
            claude_present: false,
            hooks: HookState::Missing,
        },
    }
}

fn status_at(claude: &Path) -> Status {
    let settings = read_settings(&claude.join("settings.json")).unwrap_or_default();
    let commands = our_commands(&settings);
    let hooks = if commands.is_empty() {
        HookState::Missing
    } else if commands
        .iter()
        .filter_map(|c| quoted_executable(c))
        .any(|exe| !runnable(&exe))
    {
        HookState::Broken
    } else if commands.len() < HOOK_EVENTS.len() {
        HookState::Outdated
    } else {
        HookState::Installed
    };
    Status {
        claude_present: claude.is_dir(),
        hooks,
    }
}

/// The `mira` the installed hooks call by path, when that still runs:
/// adding the events a newer version wants keeps them calling the same one.
pub fn installed_mira() -> Option<PathBuf> {
    installed_mira_in(&claude_dir()?)
}

/// [`installed_mira`] for the Claude Code config directory `claude`.
fn installed_mira_in(claude: &Path) -> Option<PathBuf> {
    let settings = read_settings(&claude.join("settings.json")).ok()?;
    our_commands(&settings)
        .iter()
        .filter_map(|c| quoted_executable(c))
        .find(|exe| runnable(exe))
}

/// The `CLAUDE_CONFIG_DIR` a hook reported, kept only when absolute.
/// Claude resolved a relative one against the directory it started in,
/// which the pane may since have left, so typed again on a resume it would
/// name another place; the resume goes without, as `shell::with_env` goes
/// without a value it cannot type as itself.
pub fn absolute_config_dir(dir: Option<String>) -> Option<String> {
    dir.filter(|d| Path::new(d).is_absolute())
}

/// Whether a Claude Code session that starts under `config_dir` (its
/// `CLAUDE_CONFIG_DIR`, None for `~/.claude`) read hooks this run had
/// already brought up to date, `SessionEnd` included: `~/.claude`'s are
/// repaired at launch, another directory's once it is in `repaired`.
/// A directory first heard of at this start is repaired after Claude read
/// its hooks, so this session's exit is not reported; the next one's is.
/// A relative one, never kept ([`absolute_config_dir`]), is never repaired:
/// pass the directory as reported, not as kept.
pub fn hooks_were_ready(config_dir: Option<&str>, repaired: &std::collections::HashSet<String>) -> bool {
    config_dir.is_none_or(|dir| repaired.contains(dir))
}

/// Brings Mirador's hooks in the Claude Code config directory `claude` —
/// one a Claude ran under with `CLAUDE_CONFIG_DIR`, which reads its hooks
/// from there — up to this version, as the app does `~/.claude`'s. Only
/// hooks that are already ours: calling a `mira` that is gone, pointed at
/// `mira` (this build's); installing fewer events, given the rest calling
/// the one they call, else `mira`. Where none are ours it installs none:
/// that is the person's decision. The hooks only; the skills are
/// `~/.claude`'s. Refuses a directory that is not absolute or not there.
/// What it did, a line per change: nothing when there was nothing to do.
pub fn repair_hooks_in(claude: &Path, mira: Option<&Path>) -> Result<Vec<String>, String> {
    if !claude.is_absolute() || !claude.is_dir() {
        return Err(format!("not a Claude Code config directory: {}", claude.display()));
    }
    let mira = match status_at(claude).hooks {
        HookState::Broken => mira.map(Path::to_path_buf),
        HookState::Outdated => installed_mira_in(claude).or_else(|| mira.map(Path::to_path_buf)),
        HookState::Missing | HookState::Installed => None,
    };
    match mira {
        Some(mira) => hooks_at(&claude.join("settings.json"), Action::Repair, &mira),
        None => Ok(Vec::new()),
    }
}

fn read_settings(path: &Path) -> Result<serde_json::Value, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(_) => Ok(serde_json::json!({})),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Setup,
    Remove,
    /// What the app does by itself when the hooks call a `mira` that moved
    /// or installed fewer events: Setup, but a status line is only ever
    /// re-pointed when it is already ours, never wrapped. Wrapping one is
    /// for an explicit setup, whose offer says it will.
    Repair,
}

/// Installs (or removes) the hooks and the skills in every Claude Code
/// account's config directory ([`account_dirs`]), the hooks calling `mira`
/// at `mira`, and in each of `seen` too, the config directories agents
/// were seen running with. Returns what it did, a line per change.
pub fn hooks(action: Action, mira: &Path, seen: &[PathBuf]) -> Result<Vec<String>, String> {
    let claude = claude_dir().ok_or("could not find your home directory")?;
    let env = std::env::var("CLAUDE_CONFIG_DIR").ok();
    let configured = crate::config::claude_accounts_in(&crate::config::load().0);
    hooks_in_each(&account_dirs(&claude, env.as_deref(), &configured, seen), action, mira)
}

/// Every Claude Code account's config directory here, as [`hooks`] reads
/// them, less those only seen in a running agent, which this process
/// cannot know: where a person's own skills are (`<dir>/skills/`).
pub fn accounts() -> Vec<PathBuf> {
    let Some(claude) = claude_dir() else { return Vec::new() };
    let env = std::env::var("CLAUDE_CONFIG_DIR").ok();
    account_dirs(&claude, env.as_deref(), &crate::config::claude_accounts_in(&crate::config::load().0), &[])
}

/// Whether `skill` is one `mira hooks setup` writes: every Mirador has
/// it, so a team requires it rather than ships it.
pub fn mirador_skill(skill: &str) -> bool {
    SKILLS.iter().any(|s| s.dir == skill)
}

/// The config directories of every Claude Code account here, each once:
/// `default` (`~/.claude`) first, always, since it is the one [`status`]
/// and the app's offer read; then `env_dir`, `CLAUDE_CONFIG_DIR` as this
/// process has it; then each of `configured`; then each of `seen`. Each
/// has its own settings.json, so its own hooks and status line: without
/// them an agent on that account lights nothing up, and its limits are
/// never kept.
pub fn account_dirs(
    default: &Path,
    env_dir: Option<&str>,
    configured: &[crate::config::ClaudeAccount],
    seen: &[PathBuf],
) -> Vec<PathBuf> {
    let env_dir = env_dir.and_then(|d| crate::config::expand_tilde(d.trim())).map(PathBuf::from);
    let mut dirs: Vec<PathBuf> = Vec::new();
    let all = std::iter::once(default.to_path_buf())
        .chain(env_dir)
        .chain(configured.iter().map(|a| PathBuf::from(&a.config_dir)))
        .chain(seen.iter().cloned());
    for dir in all {
        if !dirs.iter().any(|d| crate::usage::same_dir(d, &dir)) {
            dirs.push(dir);
        }
    }
    dirs
}

/// [`hooks_in`] for each of `dirs`, the default first. Only the default's
/// failing is an error, as only Claude Code's is in [`all_hooks`]: a
/// broken settings.json in another account is no reason to leave the rest
/// undone. Another account's directory that is not there yet is left
/// alone rather than made, so a mistyped one creates nothing. With more
/// than one, each line says which directory it was done in.
fn hooks_in_each(dirs: &[PathBuf], action: Action, mira: &Path) -> Result<Vec<String>, String> {
    let named = |dir: &Path, line: String| {
        if dirs.len() > 1 { format!("{}: {line}", dir.display()) } else { line }
    };
    let mut done = Vec::new();
    for (i, dir) in dirs.iter().enumerate() {
        if i > 0 && !dir.is_dir() {
            done.push(named(dir, "skipped, no such directory".into()));
            continue;
        }
        match hooks_in(dir, action, mira) {
            Ok(lines) => done.extend(lines.into_iter().map(|l| named(dir, l))),
            Err(e) if i == 0 => return Err(e),
            Err(e) => done.push(named(dir, e)),
        }
    }
    Ok(done)
}

/// Every harness's hooks: Claude Code's, then Codex's notify, Pi's
/// extension, OpenCode's plugin and Antigravity's hooks, each only where
/// that harness is installed. What `mira hooks setup` and the app's Set up both do — the
/// app once did Claude Code's alone, so a Pi set up from the app never
/// reported its context (#277).
///
/// Only Claude Code's failing is an error. Another's is a line of what was
/// done, and the rest still go: a broken Codex config is no reason to
/// leave Pi without its extension, nor to hide what was already done.
pub fn all_hooks(action: Action, mira: &Path, seen: &[PathBuf]) -> Result<Vec<String>, String> {
    let mut done = hooks(action, mira, seen)?;
    for (name, result) in [
        ("Codex", crate::codex_integration::notify(action, mira)),
        ("Pi", crate::pi_integration::extension_setup(action, mira)),
        ("OpenCode", crate::opencode_integration::plugin_setup(action, mira)),
        ("Antigravity", crate::antigravity_integration::hooks_setup(action, mira)),
    ] {
        match result {
            Ok(lines) => done.extend(lines),
            Err(e) => done.push(format!("{name}: {e}")),
        }
    }
    Ok(done)
}

fn hooks_in(claude: &Path, action: Action, mira: &Path) -> Result<Vec<String>, String> {
    let mut done = Vec::new();
    for skill in &SKILLS {
        done.extend(skill_at(&claude.join("skills"), skill, action)?);
    }
    done.extend(hooks_at(&claude.join("settings.json"), action, mira)?);
    Ok(done)
}

/// The hooks edit alone, against an explicit settings file — so it can be
/// tested without writing into the developer's own Claude Code config.
fn hooks_at(path: &Path, action: Action, mira: &Path) -> Result<Vec<String>, String> {
    let mut settings = read_settings(path)?;
    let hooks_obj = settings
        .as_object_mut()
        .ok_or("settings.json is not an object")?
        .entry("hooks")
        .or_insert(serde_json::json!({}));
    let mut done = Vec::new();

    match action {
        Action::Setup | Action::Repair => {
            let serde_json::Value::Object(ours) = hooks_for(mira) else { unreachable!() };
            for (hook_event, matchers) in ours {
                let entries = hooks_obj
                    .as_object_mut()
                    .ok_or("hooks is not an object")?
                    .entry(hook_event.clone())
                    .or_insert(serde_json::json!([]));
                let list = entries.as_array_mut().ok_or("hook entry is not an array")?;
                // Drop any prior hook of ours — by path, by name, or the old
                // `cmux` — then add this one: idempotent, and an earlier
                // install migrates to the current command.
                list.retain(|matcher| !is_our_hook(matcher));
                list.extend(matchers.as_array().into_iter().flatten().cloned());
                done.push(format!("installed {hook_event} hook"));
            }
        }
        Action::Remove => {
            if let Some(obj) = hooks_obj.as_object_mut() {
                for (hook_event, _) in HOOK_EVENTS {
                    if let Some(list) = obj.get_mut(*hook_event).and_then(|v| v.as_array_mut()) {
                        list.retain(|matcher| !is_our_hook(matcher));
                    }
                }
                done.push("removed Mirador hooks".into());
            }
        }
    }

    done.extend(status_line(&mut settings, action, mira));

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(
        path,
        serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    done.push(format!("updated {}", path.display()));
    Ok(done)
}

/// What a status line command is to us: our wrapper, with the user's own
/// command it runs if any, or anything else, theirs.
#[derive(Debug, PartialEq, Eq)]
enum StatusLine {
    Ours(Option<String>),
    Theirs,
}

/// The status line command that keeps Claude's limits, then runs `inner`,
/// the user's own, given as one single-quoted argument so that it comes
/// back exactly as written.
fn status_line_command(mira: &Path, inner: Option<&str>) -> String {
    let wrapper = format!("\"{}\" claude-statusline", mira.display());
    match inner {
        Some(inner) => format!("{wrapper} --run {}", sh_quote(inner)),
        None => wrapper,
    }
}

/// Reads a status line command back. Ours only in the exact form
/// `status_line_command` writes: a quoted `mira`, at any path, then
/// `claude-statusline`, then nothing, or `--run` and one quoted word that
/// is the rest of the command. A command that merely mentions
/// `claude-statusline` is the user's.
fn read_status_line(command: &str) -> StatusLine {
    let ours = || {
        let exe = quoted_executable(command)?;
        if exe.file_stem()? != "mira" {
            return None;
        }
        // Past the executable's closing quote.
        let after = &command[command[1..].find('"')? + 2..];
        let rest = after.strip_prefix(" claude-statusline")?;
        if rest.is_empty() {
            return Some(None);
        }
        sh_unquote(rest.strip_prefix(" --run ")?).map(Some)
    };
    ours().map_or(StatusLine::Theirs, StatusLine::Ours)
}

/// Whether the status line in the settings file at `settings` is our
/// wrapper: what makes Claude Code's plan limits reach Mirador.
pub fn status_line_installed(settings: &Path) -> bool {
    let settings = read_settings(settings).unwrap_or_default();
    let line = &settings["statusLine"];
    line["type"] == "command"
        && line["command"].as_str().is_some_and(|c| matches!(read_status_line(c), StatusLine::Ours(_)))
}

/// `s` as one POSIX shell word: single quotes, each `'` in it as `'\''`.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The inverse of `sh_quote`, for exactly what it writes.
fn sh_unquote(word: &str) -> Option<String> {
    let inner = word.strip_prefix('\'')?.strip_suffix('\'')?;
    let unquoted = inner.replace(r"'\''", "'");
    // Any other quote means it is not one of ours.
    (sh_quote(&unquoted) == word).then_some(unquoted)
}

/// Puts the wrapper in front of the user's `statusLine` (or in its place,
/// when there is none), or takes it out again — touching only what we
/// put there. A status line that is not a command is left as it is.
fn status_line(settings: &mut serde_json::Value, action: Action, mira: &Path) -> Vec<String> {
    let Some(obj) = settings.as_object_mut() else { return Vec::new() };
    let Some(line) = obj.get_mut("statusLine") else {
        if action != Action::Setup {
            return Vec::new();
        }
        obj.insert(
            "statusLine".into(),
            serde_json::json!({ "type": "command", "command": status_line_command(mira, None) }),
        );
        return vec!["installed statusLine".into()];
    };
    let command = (line["type"] == "command").then(|| line["command"].as_str()).flatten();
    let Some(command) = command else {
        return if action == Action::Setup { vec!["statusLine left as is".into()] } else { Vec::new() };
    };
    match (action, read_status_line(command)) {
        (Action::Setup | Action::Repair, StatusLine::Ours(inner)) => {
            line["command"] = status_line_command(mira, inner.as_deref()).into();
            vec!["updated statusLine".into()]
        }
        (Action::Setup, StatusLine::Theirs) => {
            line["command"] = status_line_command(mira, Some(command)).into();
            vec!["wrapped statusLine".into()]
        }
        (Action::Remove, StatusLine::Ours(Some(inner))) => {
            line["command"] = inner.into();
            vec!["restored statusLine".into()]
        }
        (Action::Remove, StatusLine::Ours(None)) => {
            obj.remove("statusLine");
            vec!["removed statusLine".into()]
        }
        (Action::Remove | Action::Repair, StatusLine::Theirs) => Vec::new(),
    }
}

/// A skill `mira hooks setup` installs: its directory under `skills/`,
/// which is also its `/name`, and its `SKILL.md`.
struct Skill {
    dir: &'static str,
    body: &'static str,
}

/// The skills setup installs, in order.
const SKILLS: [Skill; 2] = [MIRA_DIFF, MIRA];

const SKILL_FILE: &str = "SKILL.md";

/// Marks the file as ours. `setup` only overwrites a file carrying it and
/// `remove` only deletes one, so a hand-written skill of the same name
/// survives both — and deleting the line opts a file out of management.
const SKILL_MARKER: &str = "Installed by `mira hooks setup`";

/// `/mira-diff`. Agents already reach the diff pane through `mira diff`;
/// this is the human's affordance, which is why it opts out of model
/// invocation.
///
/// A skill rather than a `commands/mira-diff.md` file: Claude Code merged
/// custom commands into skills, both spellings still produce `/mira-diff`,
/// and skills are where new work is supposed to go. The `!` line needs
/// Claude Code 2.1.228 or newer to run; on anything older the skill still
/// loads, it just hands Claude the literal line instead of the output.
const MIRA_DIFF: Skill = Skill {
    dir: "mira-diff",
    body: r#"---
name: mira-diff
description: Open a Mirador diff pane for the work in this pane
argument-hint: [commit | range | --staged | --tab]
allowed-tools: Bash(mira diff) Bash(mira diff:*)
disable-model-invocation: true
---
<!-- Installed by `mira hooks setup`, removed by `mira hooks remove`.
     Delete the line above and Mirador stops touching this file. -->

!`mira diff $ARGUMENTS`

If the command printed an error, relay it in one line. Otherwise a diff pane
is now open for review: acknowledge in one short line, and do not describe or
summarize the diff — the pane already shows it.
"#,
};

/// `mira`, for the model: without it a plain Claude Code session in a
/// Mirador pane never learns the CLI exists — the hooks only report, and
/// only team members are told about `mira` in their prompt. Its
/// description costs every session some tokens; the body loads only when
/// invoked, and points at `--help` rather than copying it, so it does not
/// go stale.
const MIRA: Skill = Skill {
    dir: "mira",
    body: r#"---
name: mira
description: Drive Mirador, the terminal this session may be running in, with its `mira` CLI — start and message other agents, start teams, keep the task board, open a diff pane, read another pane's screen. Use when the person names Mirador, `mira` or a pane, or asks to start, message or wait for another agent or a team, or for a card on the task board. Outside Mirador (MIRA_PANE unset) it does nothing: not for git diffs, browser tabs or agent code in general.
---
<!-- Installed by `mira hooks setup`, removed by `mira hooks remove`.
     Delete the line above and Mirador stops touching this file. -->

`mira` talks to the Mirador app around this pane. Name an agent by its name
in this tab (`mira agent list` shows each agent, its name and its pane), or
any pane by its id (`mira list-tabs`).
Another tab's team: `<team>/<name>`; `mira team list` names the teams.

- `mira agent new [--role ROLE] [--tab] "task"` — start an agent beside this pane; the task is its first message
- `mira agent send NAME "message" [--wait]` — type a message into another agent, as its next prompt
- `mira agent wait NAME` — wait until it stops: exit 0 idle, 2 asking a person, 3 exited, 124 timed out
- `mira team start TEAM "task"` — start a team in a tab of its own; the task goes to its lead
- `mira team list [--defined]` — running teams and their members; `--defined`, the teams you can start
- `mira task add "title" [--to NAME]` — write a card on this tab's board, in To do; prints its id
- `mira task move ID todo|doing|needs-you|done` — move a card you wrote
- `mira task done ID` — put a card you wrote in Done
- `mira diff [COMMIT | RANGE] [--staged] [--tab]` — open a diff pane for the person to review
- `mira read-screen --pane ID [--lines N]` — another pane's screen, as plain text

The rest, and every flag: `mira --help`, then `mira <command> --help`
(`mira agent send --help`). Read it rather than guess a flag.
"#,
};

/// Installs (or removes) one skill under a Claude Code skills directory.
/// A file rather than a settings key, but the same rule as the hooks:
/// only ever touch what we put there.
fn skill_at(skills_dir: &Path, skill: &Skill, action: Action) -> Result<Vec<String>, String> {
    let dir = skills_dir.join(skill.dir);
    let path = dir.join(SKILL_FILE);
    // None = no file, Some(false) = someone else's, Some(true) = ours.
    let ours = std::fs::read_to_string(&path)
        .ok()
        .map(|text| text.contains(SKILL_MARKER));
    let mut done = Vec::new();

    match action {
        Action::Setup | Action::Repair => {
            if ours == Some(false) {
                done.push(format!("kept your own {} (not installed by Mirador)", path.display()));
                return Ok(done);
            }
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            std::fs::write(&path, skill.body).map_err(|e| e.to_string())?;
            done.push(format!("installed /{} ({})", skill.dir, path.display()));
        }
        Action::Remove => match ours {
            Some(true) => {
                std::fs::remove_file(&path).map_err(|e| e.to_string())?;
                // A skill is a directory; leaving an empty one behind
                // would show up as a broken skill. Only ours, and only if
                // nothing else was put in it.
                let _ = std::fs::remove_dir(&dir);
                done.push(format!("removed /{}", skill.dir));
            }
            Some(false) => {
                done.push(format!("kept your own {} (not installed by Mirador)", path.display()))
            }
            None => {}
        },
    }
    Ok(done)
}

/// Puts `mira` on PATH: a symlink in ~/.local/bin on unix, and on Windows
/// the install directory itself joins the user's PATH — so `mira` keeps
/// pointing at the installed app after an upgrade, and no copy goes stale.
#[cfg(unix)]
pub fn install_on_path(mira: &Path) -> Result<Vec<String>, String> {
    let home = crate::config::home_dir().ok_or("could not find your home directory")?;
    let bin_dir = PathBuf::from(home).join(".local/bin");
    std::fs::create_dir_all(&bin_dir).map_err(|e| e.to_string())?;
    let target = bin_dir.join("mira");
    let _ = std::fs::remove_file(&target);
    std::os::unix::fs::symlink(mira, &target).map_err(|e| e.to_string())?;
    Ok(vec![
        format!("installed: {} -> {}", target.display(), mira.display()),
        "make sure ~/.local/bin is on your PATH".into(),
    ])
}

/// The PowerShell that adds `dir` to the *user* PATH, saying `already` or
/// `added`. Read/modify/write through PowerShell: `setx` truncates at 1024
/// characters, which would quietly destroy a long PATH.
#[cfg_attr(not(windows), allow(dead_code))]
fn add_to_path_script(dir: &str) -> String {
    format!(
        "$dir = {}; \
         $path = [Environment]::GetEnvironmentVariable('Path', 'User'); \
         if ($null -eq $path) {{ $path = '' }} \
         if (($path -split ';') -contains $dir) {{ 'already' }} \
         else {{ \
           $new = if ($path.TrimEnd(';')) {{ $path.TrimEnd(';') + ';' + $dir }} else {{ $dir }}; \
           [Environment]::SetEnvironmentVariable('Path', $new, 'User'); 'added' \
         }}",
        crate::pty::shell::quote_for(crate::pty::shell::Kind::PowerShell, dir)
    )
}

#[cfg(windows)]
pub fn install_on_path(mira: &Path) -> Result<Vec<String>, String> {
    let dir = mira
        .parent()
        .ok_or("could not determine the install directory")?
        .to_string_lossy()
        .into_owned();
    let output = crate::proc::command("powershell.exe")
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &add_to_path_script(&dir)])
        .output()
        .map_err(|e| format!("could not update PATH: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "could not update PATH: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let mut done = if String::from_utf8_lossy(&output.stdout).trim() == "already" {
        vec![format!("{dir} is already on your PATH")]
    } else {
        vec![
            format!("added to your user PATH: {dir}"),
            "open a new terminal (or sign out and back in) to pick it up".into(),
        ]
    };
    done.push(format!("mira: {}", mira.display()));
    Ok(done)
}

/// Whether the user has answered the first-launch offer ("Not now" counts).
/// Kept beside the session, so a sandbox has its own.
fn offer_answered_path() -> PathBuf {
    crate::session::data_dir().join("claude-integration-offered")
}

pub fn offer_answered() -> bool {
    offer_answered_path().exists()
}

pub fn mark_offer_answered() {
    let path = offer_answered_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, b"");
}

/// The app offers the integration once: when Claude Code is used here, none
/// of our hooks are installed, and nobody has answered the offer yet.
pub fn should_offer(status: &Status, answered: bool) -> bool {
    status.claude_present && status.hooks == HookState::Missing && !answered
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session that starts in a config directory this run has not yet
    /// repaired read hooks without `SessionEnd`: its exit is not taken as
    /// reported. Once the directory is repaired, the next start's is.
    #[test]
    fn a_session_starting_before_its_directorys_hooks_are_repaired_is_not_marked() {
        let dir = std::env::temp_dir().join(".claude-miro").to_string_lossy().into_owned();
        let mut repaired = std::collections::HashSet::new();
        let mut m = crate::state::PaneMeta::default();
        m.take_claude_session("claude-fg:s1".into(), hooks_were_ready(Some(&dir), &repaired));
        assert!(!m.agent_ends_reported);
        repaired.insert(dir.clone());
        m.take_claude_session("claude-fg:s2".into(), hooks_were_ready(Some(&dir), &repaired));
        assert!(m.agent_ends_reported);
        // `~/.claude`'s are repaired at launch.
        assert!(hooks_were_ready(None, &Default::default()));
    }

    /// A relative `CLAUDE_CONFIG_DIR` was Claude's start directory's, which
    /// a resume may not be in: not kept. Nor is its session taken to report
    /// its exit, though kept as None it reads like the default directory:
    /// its hooks are in a directory this app never repaired.
    #[test]
    fn a_relative_config_dir_is_not_kept_nor_its_session_marked() {
        let absolute = std::env::temp_dir().join(".claude-miro").to_string_lossy().into_owned();
        assert_eq!(absolute_config_dir(Some(absolute.clone())), Some(absolute));
        assert_eq!(absolute_config_dir(None), None);
        let relative = ".claude-miro".to_string();
        assert_eq!(absolute_config_dir(Some(relative.clone())), None);
        assert!(!hooks_were_ready(Some(&relative), &Default::default()));
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mira-claude-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn read(path: &Path) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    /// A `mira` that exists, so status reads the hooks as working.
    fn fake_mira(dir: &Path) -> PathBuf {
        let mira = dir.join(if cfg!(windows) { "mira.exe" } else { "mira" });
        std::fs::write(&mira, b"").unwrap();
        mira
    }

    /// A status line the way people write them inline: sh, jq, both kinds
    /// of quotes, a command substitution, a pipe and a newline.
    const THEIR_LINE: &str = "input=$(cat); model=$(echo \"$input\" | jq -r '.model.display_name')\nprintf \"\\033[2m%s\\033[0m it's %s\" \"$model\" \"$(git branch --show-current 2>/dev/null)\"";

    fn with_line(path: &Path, line: serde_json::Value) {
        std::fs::write(path, serde_json::json!({ "statusLine": line, "model": "opus" }).to_string()).unwrap();
    }

    #[test]
    fn a_status_line_is_wrapped_and_comes_back_exactly() {
        let dir = temp_dir("line-wrap");
        let path = dir.join("settings.json");
        let mira = fake_mira(&dir);
        with_line(&path, serde_json::json!({ "type": "command", "command": THEIR_LINE, "padding": 2 }));
        let done = hooks_at(&path, Action::Setup, &mira).unwrap();
        assert!(done.contains(&"wrapped statusLine".to_string()), "{done:?}");
        let line = &read(&path)["statusLine"];
        let command = line["command"].as_str().unwrap();
        assert!(command.starts_with(&format!("\"{}\" claude-statusline --run '", mira.display())), "{command}");
        assert_eq!((&line["type"], &line["padding"]), (&"command".into(), &2.into()), "its other keys kept");
        assert_eq!(read(&path)["model"], "opus", "the rest of the file kept");

        let done = hooks_at(&path, Action::Remove, &mira).unwrap();
        assert!(done.contains(&"restored statusLine".to_string()), "{done:?}");
        let line = &read(&path)["statusLine"];
        assert_eq!(line, &serde_json::json!({ "type": "command", "command": THEIR_LINE, "padding": 2 }));
    }

    /// The shell hands `mira` the user's command as one argument, byte for
    /// byte: what `--run` then runs is what they wrote.
    // Unix only: it needs an `sh` on the test machine's PATH.
    #[cfg(unix)]
    #[test]
    fn the_shell_reads_the_quoted_command_back_unchanged() {
        let quoted = sh_quote(THEIR_LINE);
        let out = std::process::Command::new("sh").arg("-c").arg(format!("printf %s {quoted}")).output().unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), THEIR_LINE);
        assert_eq!(sh_unquote(&quoted).as_deref(), Some(THEIR_LINE));
        assert_eq!(sh_unquote("'a'b'"), None, "not one of ours");
    }

    /// The install directory reaches PowerShell as one string: a home
    /// named with a curly quote (O’Brien) ended the old one there.
    #[test]
    fn the_install_directory_stays_one_string_in_the_path_script() {
        let q = '\u{2019}';
        let script = add_to_path_script(&format!(r"C:\Users\O{q}Brien\AppData\Local\Mirador"));
        assert!(script.starts_with(&format!(r"$dir = 'C:\Users\O{q}{q}Brien\AppData\Local\Mirador'; ")), "{script}");
    }

    #[test]
    fn with_no_status_line_ours_goes_in_and_comes_out_again() {
        let dir = temp_dir("line-none");
        let path = dir.join("settings.json");
        let mira = fake_mira(&dir);
        hooks_at(&path, Action::Setup, &mira).unwrap();
        let expected = format!("\"{}\" claude-statusline", mira.display());
        assert_eq!(read(&path)["statusLine"], serde_json::json!({ "type": "command", "command": expected }));
        let done = hooks_at(&path, Action::Remove, &mira).unwrap();
        assert!(done.contains(&"removed statusLine".to_string()), "{done:?}");
        assert!(read(&path).get("statusLine").is_none());
    }

    #[test]
    fn setup_twice_wraps_once_and_a_moved_mira_is_rewrapped() {
        let dir = temp_dir("line-twice");
        let path = dir.join("settings.json");
        let mira = fake_mira(&dir);
        with_line(&path, serde_json::json!({ "type": "command", "command": THEIR_LINE }));
        hooks_at(&path, Action::Setup, &mira).unwrap();
        let once = read(&path);
        hooks_at(&path, Action::Setup, &mira).unwrap();
        assert_eq!(read(&path), once, "the same file");

        let moved = dir.join("Moved App").join("mira");
        hooks_at(&path, Action::Setup, &moved).unwrap();
        let command = read(&path)["statusLine"]["command"].as_str().unwrap().to_string();
        assert_eq!(command, status_line_command(&moved, Some(THEIR_LINE)));
        hooks_at(&path, Action::Remove, &moved).unwrap();
        assert_eq!(read(&path)["statusLine"]["command"], THEIR_LINE);
    }

    /// The app's own repair, run with no one asking: it re-points our
    /// wrapper at a moved `mira`, and never wraps the user's line, which
    /// only an explicit setup (whose offer says so) may do.
    #[test]
    fn repair_follows_our_wrapper_and_never_wraps_theirs() {
        let dir = temp_dir("line-repair");
        let path = dir.join("settings.json");
        let mira = fake_mira(&dir);
        with_line(&path, serde_json::json!({ "type": "command", "command": THEIR_LINE }));
        let before = std::fs::read_to_string(&path).unwrap();
        hooks_at(&path, Action::Repair, &mira).unwrap();
        assert_eq!(read(&path)["statusLine"], serde_json::json!({ "type": "command", "command": THEIR_LINE }));
        assert!(read(&path)["hooks"]["Stop"].is_array(), "the hooks are repaired");
        assert_ne!(std::fs::read_to_string(&path).unwrap(), before);

        let old = dir.join("Old App").join("mira");
        with_line(&path, serde_json::json!({ "type": "command", "command": status_line_command(&old, Some(THEIR_LINE)) }));
        hooks_at(&path, Action::Repair, &mira).unwrap();
        assert_eq!(read(&path)["statusLine"]["command"], status_line_command(&mira, Some(THEIR_LINE)));

        // With no status line at all, repair adds none.
        std::fs::write(&path, "{}").unwrap();
        hooks_at(&path, Action::Repair, &mira).unwrap();
        assert!(read(&path).get("statusLine").is_none());
    }

    /// Only the exact form we write is ours: a command that merely
    /// mentions the subcommand is the user's, wrapped and given back whole.
    #[test]
    fn a_command_that_mentions_claude_statusline_is_theirs() {
        let mira = PathBuf::from("/opt/Mirador/mira");
        let lookalikes = [
            "echo claude-statusline --run 'x'".to_string(),
            "\"/usr/bin/env\" claude-statusline".to_string(),
            format!("{} --verbose", status_line_command(&mira, None)),
            format!("{}; date", status_line_command(&mira, Some("echo hi"))),
        ];
        for theirs in lookalikes {
            assert_eq!(read_status_line(&theirs), StatusLine::Theirs, "{theirs}");
            let dir = temp_dir("line-lookalike");
            let path = dir.join("settings.json");
            with_line(&path, serde_json::json!({ "type": "command", "command": theirs }));
            hooks_at(&path, Action::Repair, &mira).unwrap();
            assert_eq!(read(&path)["statusLine"]["command"], theirs.as_str(), "repair leaves it");
            hooks_at(&path, Action::Setup, &mira).unwrap();
            assert_eq!(read(&path)["statusLine"]["command"], status_line_command(&mira, Some(&theirs)));
            hooks_at(&path, Action::Remove, &mira).unwrap();
            assert_eq!(read(&path)["statusLine"]["command"], theirs.as_str(), "back byte for byte");
        }
        assert_eq!(read_status_line(&status_line_command(&mira, Some("a b"))), StatusLine::Ours(Some("a b".into())));
        assert_eq!(read_status_line(&status_line_command(&mira, None)), StatusLine::Ours(None));
    }

    #[test]
    fn a_status_line_that_is_not_a_command_is_left_alone() {
        let mira = PathBuf::from("/opt/mira");
        for line in [serde_json::json!({ "type": "static", "text": "hi" }), serde_json::json!("just a string")] {
            let mut settings = serde_json::json!({ "statusLine": line.clone() });
            assert_eq!(status_line(&mut settings, Action::Setup, &mira), ["statusLine left as is"]);
            assert_eq!(status_line(&mut settings, Action::Remove, &mira), Vec::<String>::new());
            assert_eq!(settings["statusLine"], line);
        }
    }

    #[test]
    fn remove_with_no_status_line_of_ours_changes_nothing() {
        let mira = PathBuf::from("/opt/mira");
        let theirs = serde_json::json!({ "statusLine": { "type": "command", "command": THEIR_LINE } });
        for before in [theirs, serde_json::json!({})] {
            let mut settings = before.clone();
            assert!(status_line(&mut settings, Action::Remove, &mira).is_empty());
            assert_eq!(settings, before);
        }
    }

    #[test]
    fn hooks_call_mira_by_its_absolute_path_quoted() {
        let dir = temp_dir("abs");
        let path = dir.join("settings.json");
        let mira = dir.join("Program Files").join("mira.exe");
        hooks_at(&path, Action::Setup, &mira).unwrap();
        let settings = read(&path);
        let command = settings["hooks"]["Stop"][0]["hooks"][0]["command"].as_str().unwrap();
        assert_eq!(command, format!("\"{}\" claude-hook stop", mira.display()));
        assert_eq!(quoted_executable(command), Some(mira));
    }

    /// The hooks an agent on a remote is given: one matcher per event,
    /// calling the `mira` named, as setup installs them.
    #[test]
    fn hooks_for_a_mira_name_it_for_every_event() {
        let mira = Path::new("/home/me/.mirador/bin/mira-1.2.3");
        let hooks = hooks_for(mira);
        assert_eq!(hooks.as_object().unwrap().len(), HOOK_EVENTS.len());
        for (event, cli) in HOOK_EVENTS {
            assert_eq!(hooks[*event][0]["hooks"][0]["command"], format!("\"{}\" claude-hook {cli}", mira.display()), "{event}");
        }
    }

    #[test]
    fn setup_installs_one_hook_per_event() {
        let dir = temp_dir("events");
        let path = dir.join("settings.json");
        hooks_at(&path, Action::Setup, &fake_mira(&dir)).unwrap();
        let settings = read(&path);
        for (event, _) in HOOK_EVENTS {
            assert_eq!(settings["hooks"][*event].as_array().unwrap().len(), 1, "{event}");
        }
    }

    #[test]
    fn setup_is_idempotent_and_leaves_other_hooks_alone() {
        let dir = temp_dir("idem");
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"someone-elses-tool"}]}]},"model":"opus"}"#,
        )
        .unwrap();
        let mira = fake_mira(&dir);
        hooks_at(&path, Action::Setup, &mira).unwrap();
        hooks_at(&path, Action::Setup, &mira).unwrap();

        let settings = read(&path);
        assert_eq!(settings["model"], "opus", "unrelated settings must survive");
        let stop = settings["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2, "running setup twice must not duplicate ours");
        assert!(
            stop.iter().any(|m| m["hooks"][0]["command"] == "someone-elses-tool"),
            "another tool's hook must survive"
        );
    }

    #[test]
    fn remove_takes_only_our_hooks_back_out() {
        let dir = temp_dir("remove");
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"someone-elses-tool"}]}]}}"#,
        )
        .unwrap();
        let mira = fake_mira(&dir);
        hooks_at(&path, Action::Setup, &mira).unwrap();
        hooks_at(&path, Action::Remove, &mira).unwrap();

        let stop = read(&path)["hooks"]["Stop"].as_array().unwrap().clone();
        assert_eq!(stop.len(), 1);
        assert_eq!(stop[0]["hooks"][0]["command"], "someone-elses-tool");
    }

    #[test]
    fn earlier_hooks_are_migrated_not_duplicated() {
        // The by-name form, and the even older `cmux` one.
        for old in ["mira claude-hook stop", "cmux claude-hook stop"] {
            let dir = temp_dir("legacy");
            let path = dir.join("settings.json");
            std::fs::write(
                &path,
                format!(r#"{{"hooks":{{"Stop":[{{"hooks":[{{"type":"command","command":"{old}"}}]}}]}}}}"#),
            )
            .unwrap();
            let mira = fake_mira(&dir);
            hooks_at(&path, Action::Setup, &mira).unwrap();
            let stop = read(&path)["hooks"]["Stop"].as_array().unwrap().clone();
            assert_eq!(stop.len(), 1, "{old} should be replaced");
            assert_eq!(stop[0]["hooks"][0]["command"], hook_command(&mira, "stop"));
        }
    }

    #[test]
    fn status_tells_missing_installed_and_broken_apart() {
        let claude = temp_dir("status");
        assert_eq!(
            status_at(&claude),
            Status { claude_present: true, hooks: HookState::Missing }
        );

        let mira = fake_mira(&claude);
        hooks_at(&claude.join("settings.json"), Action::Setup, &mira).unwrap();
        assert_eq!(status_at(&claude).hooks, HookState::Installed);

        // An install from before the wall's events: still ours, but short.
        let path = claude.join("settings.json");
        let mut settings = read(&path);
        settings["hooks"].as_object_mut().unwrap().remove("PostToolUse");
        std::fs::write(&path, settings.to_string()).unwrap();
        assert_eq!(status_at(&claude).hooks, HookState::Outdated);
        hooks_at(&path, Action::Setup, &mira).unwrap();
        assert_eq!(status_at(&claude).hooks, HookState::Installed);

        // The app moved: the path in the hooks is gone.
        std::fs::remove_file(&mira).unwrap();
        assert_eq!(status_at(&claude).hooks, HookState::Broken);

        // The by-name form is not ours to judge: it works if mira is on PATH.
        // From before the wall, it is only short of events.
        std::fs::write(
            claude.join("settings.json"),
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"mira claude-hook stop"}]}]}}"#,
        )
        .unwrap();
        assert_eq!(status_at(&claude).hooks, HookState::Outdated);

        let nowhere = std::env::temp_dir().join(format!("mira-claude-absent-{}", std::process::id()));
        assert!(!status_at(&nowhere).claude_present);
    }

    /// Claude exiting is what keeps a restart from resuming its
    /// conversation on Windows: an install from before it is short, and
    /// setup adds it.
    #[test]
    fn an_install_without_the_session_end_hook_is_outdated() {
        assert!(HOOK_EVENTS.contains(&("SessionEnd", "session-end")));
        let claude = temp_dir("sessionend");
        let path = claude.join("settings.json");
        let mira = fake_mira(&claude);
        install_before_session_end(&claude, &mira);
        assert_eq!(status_at(&claude).hooks, HookState::Outdated);
        hooks_at(&path, Action::Setup, &mira).unwrap();
        assert_eq!(status_at(&claude).hooks, HookState::Installed);
        assert_eq!(read(&path)["hooks"]["SessionEnd"][0]["hooks"][0]["command"], hook_command(&mira, "session-end"));
    }

    /// Mirador's hooks in `claude` as a version before `SessionEnd`
    /// installed them, calling `mira`.
    fn install_before_session_end(claude: &Path, mira: &Path) {
        let path = claude.join("settings.json");
        hooks_at(&path, Action::Setup, mira).unwrap();
        let mut settings = read(&path);
        settings["hooks"].as_object_mut().unwrap().remove("SessionEnd").unwrap();
        std::fs::write(&path, settings.to_string()).unwrap();
    }

    /// A Claude run under `CLAUDE_CONFIG_DIR` reads its hooks from there:
    /// ours there, from before `SessionEnd`, get it, still calling the
    /// `mira` they call — and nothing is written anywhere else, the
    /// default directory included.
    #[test]
    fn another_config_dirs_hooks_are_repaired_there_only() {
        let default = temp_dir("repair-default");
        let other = temp_dir("repair-other");
        let this = fake_mira(&default);
        let theirs = fake_mira(&other);
        install_before_session_end(&default, &this);
        install_before_session_end(&other, &theirs);
        let untouched = std::fs::read(default.join("settings.json")).unwrap();

        assert!(!repair_hooks_in(&other, Some(&this)).unwrap().is_empty());
        assert_eq!(status_at(&other).hooks, HookState::Installed);
        let hooks = &read(&other.join("settings.json"))["hooks"];
        assert_eq!(hooks["SessionEnd"][0]["hooks"][0]["command"], hook_command(&theirs, "session-end"));
        assert_eq!(hooks["Stop"][0]["hooks"][0]["command"], hook_command(&theirs, "stop"));
        assert_eq!(std::fs::read(default.join("settings.json")).unwrap(), untouched);
        assert_eq!(repair_hooks_in(&other, Some(&this)), Ok(Vec::new()), "up to date");

        // The `mira` they call gone, the app moved: pointed at this one.
        std::fs::remove_file(&theirs).unwrap();
        assert_eq!(status_at(&other).hooks, HookState::Broken);
        repair_hooks_in(&other, Some(&this)).unwrap();
        let hooks = &read(&other.join("settings.json"))["hooks"];
        assert_eq!(hooks["SessionEnd"][0]["hooks"][0]["command"], hook_command(&this, "session-end"));
        assert_eq!(std::fs::read(default.join("settings.json")).unwrap(), untouched);
    }

    /// Hooks the person never set up there are not a repair's to install.
    #[test]
    fn a_config_dir_without_our_hooks_is_left_alone() {
        let other = temp_dir("repair-missing");
        let this = fake_mira(&other);
        let path = other.join("settings.json");
        std::fs::write(&path, r#"{"model":"opus"}"#).unwrap();
        assert_eq!(repair_hooks_in(&other, Some(&this)), Ok(Vec::new()));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), r#"{"model":"opus"}"#);
        let bare = temp_dir("repair-bare");
        assert_eq!(repair_hooks_in(&bare, Some(&this)), Ok(Vec::new()));
        assert!(!bare.join("settings.json").exists());
    }

    #[test]
    fn a_relative_or_missing_config_dir_is_refused() {
        let this = fake_mira(&temp_dir("repair-refused"));
        assert!(repair_hooks_in(Path::new(".claude-miro"), Some(&this)).is_err());
        let gone = std::env::temp_dir().join(format!("mira-claude-gone-{}", std::process::id()));
        assert!(repair_hooks_in(&gone, Some(&this)).is_err());
        assert!(!gone.exists());
    }

    #[test]
    fn hooks_calling_mira_by_a_verbatim_path_are_broken_though_it_exists() {
        let claude = temp_dir("verbatim");
        let mira = fake_mira(&claude);
        // On unix this path does not exist at all, so only Windows CI shows
        // the prefix itself is what makes it broken.
        let verbatim = PathBuf::from(format!(r"\\?\{}", mira.display()));
        hooks_at(&claude.join("settings.json"), Action::Setup, &verbatim).unwrap();
        assert_eq!(status_at(&claude).hooks, HookState::Broken);
    }

    #[test]
    fn the_offer_is_made_once_and_only_where_it_applies() {
        let present = |hooks| Status { claude_present: true, hooks };
        assert!(should_offer(&present(HookState::Missing), false));
        assert!(!should_offer(&present(HookState::Missing), true), "answered already");
        assert!(!should_offer(&present(HookState::Installed), false), "already set up");
        assert!(!should_offer(&present(HookState::Broken), false), "repaired, not offered");
        assert!(!should_offer(&present(HookState::Outdated), false), "upgraded, not offered");
        assert!(
            !should_offer(&Status { claude_present: false, hooks: HookState::Missing }, false),
            "no Claude Code here"
        );
    }

    /// A throwaway `skills/` directory (the parent the skill goes under).
    fn temp_skills(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mira-skills-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn skill_path(skills: &Path, skill: &Skill) -> PathBuf {
        skills.join(skill.dir).join(SKILL_FILE)
    }

    #[test]
    fn setup_installs_each_skill_and_remove_takes_it_back() {
        for skill in &SKILLS {
            let skills = temp_skills(&format!("roundtrip-{}", skill.dir));
            let path = skill_path(&skills, skill);

            skill_at(&skills, skill, Action::Setup).unwrap();
            let first = std::fs::read_to_string(&path).unwrap();
            assert!(first.starts_with(&format!("---\nname: {}\n", skill.dir)), "{first}");
            assert!(first.contains(SKILL_MARKER), "remove could never take it back");

            skill_at(&skills, skill, Action::Setup).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), first, "not idempotent");

            skill_at(&skills, skill, Action::Remove).unwrap();
            assert!(!path.exists(), "remove should delete our {}", skill.dir);
            // A skill is a directory: an empty one left behind reads as a
            // broken skill in Claude Code.
            assert!(!skills.join(skill.dir).exists(), "the {} dir should go too", skill.dir);
        }
    }

    /// The person types `/mira-diff`; the model reaches for `mira` itself.
    #[test]
    fn mira_diff_is_for_the_person_and_mira_for_the_model() {
        assert!(MIRA_DIFF.body.contains("mira diff $ARGUMENTS"), "should call mira diff");
        assert!(
            MIRA_DIFF.body.contains("disable-model-invocation: true"),
            "the human types this one; agents already have `mira diff`"
        );
        assert!(!MIRA.body.contains("disable-model-invocation"), "the model must see it");
        assert!(MIRA.body.contains("`mira <command> --help`"), "points at the real help");
        assert!(
            MIRA.body.contains("Another tab's team: `<team>/<name>`"),
            "says how to reach another tab's team"
        );
    }

    /// The directory cleanup must not take anything that isn't ours.
    #[test]
    fn remove_keeps_a_skill_directory_that_holds_other_files() {
        let skills = temp_skills("companion");
        skill_at(&skills, &MIRA_DIFF, Action::Setup).unwrap();
        let theirs = skills.join(MIRA_DIFF.dir).join("notes.md");
        std::fs::write(&theirs, "mine").unwrap();

        skill_at(&skills, &MIRA_DIFF, Action::Remove).unwrap();

        assert!(!skill_path(&skills, &MIRA_DIFF).exists(), "ours should go");
        assert!(theirs.exists(), "a file someone else put there must survive");
    }

    /// A user's own `/mira-diff` or `mira` skill must survive both actions.
    /// Without the marker check, setup would silently overwrite a skill
    /// someone wrote themselves — and remove would delete it.
    #[test]
    fn a_hand_written_skill_of_the_same_name_is_never_touched() {
        for skill in &SKILLS {
            let skills = temp_skills(&format!("foreign-{}", skill.dir));
            let path = skill_path(&skills, skill);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mine = "---\ndescription: my own thing\n---\n!`echo hi`\n";
            std::fs::write(&path, mine).unwrap();

            skill_at(&skills, skill, Action::Setup).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), mine, "setup clobbered {}", skill.dir);

            skill_at(&skills, skill, Action::Remove).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), mine, "remove deleted {}", skill.dir);
        }
    }

    /// Removing from a directory that never had the skills is a no-op,
    /// not an error — `hooks remove` runs on machines that never ran setup.
    #[test]
    fn remove_without_an_install_is_quiet() {
        let skills = temp_skills("absent");
        for skill in &SKILLS {
            assert!(skill_at(&skills, skill, Action::Remove).unwrap().is_empty());
            assert!(!skill_path(&skills, skill).exists());
        }
    }

    #[test]
    fn setup_wraps_the_status_line_of_every_account() {
        let root = temp_dir("accounts");
        let mira = fake_mira(&root);
        let (work, mine, missing) = (root.join("work"), root.join("mine"), root.join("typo"));
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&mine).unwrap();
        with_line(&mine.join("settings.json"), serde_json::json!({ "type": "command", "command": "~/bin/mine" }));
        let dirs = [work.clone(), mine.clone(), missing.clone()];
        let done = hooks_in_each(&dirs, Action::Setup, &mira).unwrap();
        assert!(done.contains(&format!("{}: installed statusLine", work.display())), "{done:?}");
        assert!(done.contains(&format!("{}: wrapped statusLine", mine.display())), "{done:?}");
        assert!(done.contains(&format!("{}: skipped, no such directory", missing.display())), "{done:?}");
        for dir in [&work, &mine] {
            assert!(status_line_installed(&dir.join("settings.json")), "{}", dir.display());
            assert_eq!(status_at(dir).hooks, HookState::Installed);
        }
        assert!(!missing.exists(), "a directory not there is not made");

        // Another account's broken settings are a line; the default's an error.
        std::fs::write(mine.join("settings.json"), "{not json").unwrap();
        let done = hooks_in_each(&dirs, Action::Remove, &mira).unwrap();
        assert!(done.iter().any(|l| l.starts_with(&format!("{}: ", mine.display())) && l.contains("settings.json")), "{done:?}");
        assert!(!status_line_installed(&work.join("settings.json")));
        assert!(hooks_in_each(&[mine.clone(), work.clone()], Action::Setup, &mira).is_err());
    }

    #[test]
    fn setup_covers_each_account_directory_once() {
        let root = std::env::temp_dir().join("mira-setup-dirs");
        let default = root.join(".claude");
        let work = root.join("work");
        let account = |dir: &Path| crate::config::ClaudeAccount { name: "".into(), config_dir: dir.display().to_string() };
        let configured = [account(&work), account(&default), account(&root.join("work/"))];
        assert_eq!(account_dirs(&default, None, &configured, &[]), [default.clone(), work.clone()]);
        // CLAUDE_CONFIG_DIR, when set, comes after ~/.claude, still first.
        let side = root.join("side");
        let configured = [account(&work), account(&default)];
        assert_eq!(
            account_dirs(&default, Some(&side.display().to_string()), &configured, &[]),
            [default.clone(), side.clone(), work.clone()]
        );
        let env = format!("{}/", work.display());
        assert_eq!(account_dirs(&default, Some(&env), &configured, &[]), [default.clone(), PathBuf::from(&env)]);
        // The directories agents run with, which the app's setup adds.
        let seen = [side.clone(), root.join("seen")];
        assert_eq!(
            account_dirs(&default, None, &configured, &seen),
            [default.clone(), work.clone(), side.clone(), root.join("seen")]
        );
        assert_eq!(account_dirs(&default, Some(""), &[], &[]), [default]);
    }

    #[test]
    fn hooks_in_does_both_skills_and_the_settings() {
        let claude = temp_dir("both");
        let skills = claude.join("skills");
        let mira = fake_mira(&claude);
        let done = hooks_in(&claude, Action::Setup, &mira).unwrap();
        for skill in &SKILLS {
            let installed = format!("installed /{} ", skill.dir);
            assert!(done.iter().any(|l| l.starts_with(&installed)), "{done:?}");
            assert!(skill_path(&skills, skill).exists());
        }
        assert_eq!(status_at(&claude).hooks, HookState::Installed);

        let done = hooks_in(&claude, Action::Remove, &mira).unwrap();
        for skill in &SKILLS {
            assert!(done.contains(&format!("removed /{}", skill.dir)), "{done:?}");
            assert!(!skill_path(&skills, skill).exists());
        }
        assert_eq!(status_at(&claude).hooks, HookState::Missing);
    }
}
