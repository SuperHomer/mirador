//! The Antigravity integration: a named hook, `mira`, in the Antigravity
//! CLI's global `hooks.json`, that reports an `agy`'s conversation and
//! turns to Mirador as Claude Code's hooks do — through `mira agy-hook`,
//! which reads agy's payload and goes on as `mira agent-hook`. `mira hooks
//! setup` and `remove` do this after the other harnesses'.
//!
//! The file is an object of named hooks, so ours is one key beside the
//! person's, and setup and remove touch that key alone. A file that does
//! not parse is left as it is rather than replaced. agy has no hook for a
//! permission prompt and none that reports its context: what it says is
//! its conversation, its model and when it works and stops.

use std::path::{Path, PathBuf};

use crate::claude_integration::Action;

/// Our hook's name in `hooks.json`.
const KEY: &str = "mira";

/// agy's directory: always `~/.gemini`, which it shares with Gemini CLI.
/// It has no variable to move it.
pub fn gemini_dir() -> Option<PathBuf> {
    crate::config::home_dir().map(|home| PathBuf::from(home).join(".gemini"))
}

fn hooks_file(gemini: &Path) -> PathBuf {
    gemini.join("config").join("hooks.json")
}

/// Whether agy runs our hook: its `hooks.json` has a `mira` key.
pub fn installed() -> bool {
    gemini_dir().is_some_and(|dir| installed_at(&hooks_file(&dir)))
}

fn installed_at(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .is_some_and(|hooks| hooks.get(KEY).is_some())
}

/// The command a handler runs. In double quotes, which both `sh -c` and
/// `cmd /c` (agy's shell on Windows) read as one word, as Claude Code's
/// hooks quote it.
fn command(mira: &Path) -> String {
    format!("\"{}\" agy-hook", mira.display())
}

/// Our named hook, calling `mira` at `mira`: the events that say agy
/// started, went to work, and stopped. The hook reads which from its
/// payload, so every handler runs the same command. A short timeout: it
/// never waits on anything, and agy waits on it.
///
/// No `PostToolUse`: it tells the app only that an agent went back to
/// work after a permission prompt, which agy never reports, and it would
/// start a `mira` on every tool call while agy waits.
pub fn hook_for(mira: &Path) -> serde_json::Value {
    let handler = serde_json::json!({ "type": "command", "command": command(mira), "timeout": 5 });
    serde_json::json!({
        "SessionStart": [handler],
        "PreInvocation": [handler],
        "Stop": [handler],
    })
}

/// Sets up (or removes) our hook, calling `mira` at `mira`. Only where
/// agy (or Gemini CLI) has been used: `~/.gemini` must exist, and is
/// never created. `Repair` (what the app does by itself) leaves it alone.
/// Returns what it did, a line per change.
pub fn hooks_setup(action: Action, mira: &Path) -> Result<Vec<String>, String> {
    if action == Action::Repair {
        return Ok(Vec::new());
    }
    let dir = gemini_dir().ok_or("could not find your home directory")?;
    if !dir.is_dir() {
        return Ok(vec![format!("skipped Antigravity: no {}", dir.display())]);
    }
    hooks_at(&hooks_file(&dir), action, mira)
}

/// The edit alone, against an explicit `hooks.json`, so it can be tested
/// without touching the developer's own `~/.gemini`.
fn hooks_at(path: &Path, action: Action, mira: &Path) -> Result<Vec<String>, String> {
    let left = |why: String| format!("{}: {why}; left as it is", path.display());
    let mut hooks: serde_json::Map<String, serde_json::Value> = match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(serde_json::Value::Object(hooks)) => hooks,
            Ok(_) => return Err(left("not a JSON object".into())),
            Err(e) => return Err(left(format!("not JSON: {e}"))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(e) => return Err(left(e.to_string())),
    };
    let done = match action {
        Action::Repair => return Ok(Vec::new()),
        Action::Setup => {
            let ours = hook_for(mira);
            if hooks.get(KEY) == Some(&ours) {
                return Ok(vec![format!("Antigravity hooks already set up in {}", path.display())]);
            }
            hooks.insert(KEY.into(), ours);
            "set up Antigravity hooks"
        }
        Action::Remove => {
            if hooks.shift_remove(KEY).is_none() {
                return Ok(vec![format!("no Mirador hook in {}", path.display())]);
            }
            "removed Antigravity hooks"
        }
    };
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir_all(path.parent().expect("in config/")).map_err(fail)?;
    let text = serde_json::to_string_pretty(&hooks).expect("JSON serializes") + "\n";
    std::fs::write(path, text).map_err(fail)?;
    Ok(vec![done.to_string(), format!("updated {}", path.display())])
}

/// Whether agy is known to have lost the conversation `id`: under `home`,
/// its conversations directory is there and holds no `<id>.db`. Its
/// `--conversation` would then have nothing to resume. With no such
/// directory (agy never used here, or stored elsewhere by a later
/// version), it tells nothing.
pub fn conversation_gone(home: &Path, id: &str) -> bool {
    let dir = home.join(".gemini").join("antigravity-cli").join("conversations");
    dir.is_dir() && !dir.join(format!("{id}.db")).exists()
}

/// What `mira agy-hook` prints for `payload`: a role's prompt, given at
/// the session's start as a system message agy keeps in the conversation
/// (`injectSteps`), when `prompt` reads it — the file the agy was started
/// with in `agents::AGY_PROMPT`. Otherwise `{}`, the empty answer agy
/// requires of every hook.
pub fn hook_answer(payload: &serde_json::Value, prompt: impl FnOnce() -> Option<String>) -> String {
    let prompt = (payload["hookEventName"] == "SessionStart")
        .then(prompt)
        .flatten()
        .filter(|p| !p.trim().is_empty());
    match prompt {
        Some(prompt) => {
            serde_json::json!({ "injectSteps": [{ "systemMessage": { "systemMessage": prompt } }] }).to_string()
        }
        None => "{}".into(),
    }
}

/// Whether a role may start agy: only with our hook in place, which gives
/// it its prompt and reports when it is done.
pub fn ready_for_roles() -> Result<(), String> {
    ready_at(gemini_dir().as_deref())
}

fn ready_at(gemini: Option<&Path>) -> Result<(), String> {
    if gemini.is_some_and(|dir| installed_at(&hooks_file(dir))) {
        return Ok(());
    }
    Err("an Antigravity role needs Mirador's hooks in agy, which give it its prompt: \
         run `mira hooks setup` (or the palette's App: Set Up Claude Code Integration)"
        .into())
}

/// What an agy hook payload reports, in `mira agent-hook`'s words: its
/// event, conversation and model. None for an event we do not take.
#[derive(Debug, PartialEq, Eq)]
pub struct HookReport {
    pub event: &'static str,
    pub session: Option<String>,
    pub model: Option<String>,
}

/// Reads an agy hook payload. `PreInvocation` runs before each call to the
/// model, so it is work starting, as `prompt-submit` is; a `Stop` on an
/// error is `stop-failure`, so a failed turn does not read as finished.
/// A conversation id that is not plain enough to type into a shell is
/// dropped, as every session id is.
pub fn hook_report(payload: &serde_json::Value) -> Option<HookReport> {
    let event = match payload["hookEventName"].as_str()? {
        "SessionStart" => "session-start",
        "PreInvocation" => "prompt-submit",
        "Stop" if payload["terminationReason"] == "ERROR" => "stop-failure",
        "Stop" => "stop",
        _ => return None,
    };
    let text = |key: &str| payload[key].as_str().filter(|s| !s.is_empty()).map(String::from);
    Some(HookReport {
        event,
        session: text("conversationId").filter(|id| crate::agents::is_safe_id(id)),
        model: text("modelName"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mira-agy-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn mira() -> PathBuf {
        std::env::temp_dir().join("Mirador dev.app/mira")
    }

    fn read(path: &Path) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn the_hook_runs_mira_quoted_on_each_event() {
        let hook = hook_for(&mira());
        let command = format!("\"{}\" agy-hook", mira().display());
        for event in ["SessionStart", "PreInvocation", "Stop"] {
            assert_eq!(hook[event][0]["command"], command, "{event}");
            assert_eq!(hook[event][0]["type"], "command");
            assert!(hook[event][0]["timeout"].as_u64().is_some_and(|t| t <= 10));
        }
        assert_eq!(hook.as_object().unwrap().len(), 3, "{hook}");
    }

    #[test]
    fn setup_creates_the_file_once_and_remove_takes_ours_out() {
        let dir = temp_dir("fresh");
        let path = hooks_file(&dir);
        assert!(!installed_at(&path));
        let done = hooks_at(&path, Action::Setup, &mira()).unwrap();
        assert_eq!(done[0], "set up Antigravity hooks");
        assert_eq!(read(&path), json!({ "mira": hook_for(&mira()) }));
        assert!(installed_at(&path));

        let once = std::fs::read_to_string(&path).unwrap();
        let again = hooks_at(&path, Action::Setup, &mira()).unwrap();
        assert!(again[0].contains("already"), "{again:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), once, "setup twice is setup once");

        // A moved app re-points it.
        let moved = std::env::temp_dir().join("elsewhere/mira");
        hooks_at(&path, Action::Setup, &moved).unwrap();
        assert_eq!(read(&path)["mira"], hook_for(&moved));

        hooks_at(&path, Action::Remove, &mira()).unwrap();
        assert_eq!(read(&path), json!({}));
        assert!(!installed_at(&path));
        assert!(hooks_at(&path, Action::Remove, &mira()).unwrap()[0].starts_with("no Mirador hook"));
    }

    #[test]
    fn the_person_s_own_hooks_are_kept_in_their_order() {
        let dir = temp_dir("theirs");
        let path = hooks_file(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let theirs = json!({
            "lint": { "PostToolUse": [{ "matcher": "run_command", "hooks": [{ "command": "./lint.sh" }] }] },
            "gate": { "enabled": false, "PreInvocation": [{ "command": "./gate.sh" }] },
        });
        std::fs::write(&path, serde_json::to_string(&theirs).unwrap()).unwrap();

        hooks_at(&path, Action::Setup, &mira()).unwrap();
        let hooks = read(&path);
        let keys: Vec<&String> = hooks.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["lint", "gate", "mira"]);
        assert_eq!(hooks["lint"], theirs["lint"]);
        assert_eq!(hooks["gate"], theirs["gate"]);

        hooks_at(&path, Action::Remove, &mira()).unwrap();
        assert_eq!(read(&path), theirs);
    }

    #[test]
    fn a_file_that_does_not_parse_is_left_alone() {
        let dir = temp_dir("broken");
        let path = hooks_file(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        for text in ["{ \"lint\": ", "[1, 2]"] {
            std::fs::write(&path, text).unwrap();
            for action in [Action::Setup, Action::Remove] {
                let err = hooks_at(&path, action, &mira()).unwrap_err();
                assert!(err.contains("left as it is"), "{err}");
                assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
            }
            assert!(!installed_at(&path));
        }
    }

    #[test]
    fn repair_does_nothing() {
        let dir = temp_dir("repair");
        let path = hooks_file(&dir);
        assert_eq!(hooks_at(&path, Action::Repair, &mira()).unwrap(), Vec::<String>::new());
        assert!(!path.exists());
    }

    #[test]
    fn answers_a_session_start_with_the_role_s_prompt() {
        let start = json!({ "hookEventName": "SessionStart", "conversationId": "c1" });
        let answer: serde_json::Value =
            serde_json::from_str(&hook_answer(&start, || Some("You review.\n\"Quoted\"".into()))).unwrap();
        assert_eq!(answer, json!({ "injectSteps": [{ "systemMessage": { "systemMessage": "You review.\n\"Quoted\"" } }] }));
        // No prompt, an empty one, or another event: the empty answer.
        assert_eq!(hook_answer(&start, || None), "{}");
        assert_eq!(hook_answer(&start, || Some(" \n".into())), "{}");
        let stop = json!({ "hookEventName": "Stop" });
        assert_eq!(hook_answer(&stop, || panic!("read only at the start")), "{}");
        assert_eq!(hook_answer(&serde_json::Value::Null, || panic!("not a payload")), "{}");
    }

    #[test]
    fn a_role_starts_agy_only_with_our_hook() {
        let dir = temp_dir("ready");
        let err = ready_at(Some(&dir)).unwrap_err();
        assert!(err.contains("mira hooks setup"), "{err}");
        assert!(ready_at(None).is_err());
        hooks_at(&hooks_file(&dir), Action::Setup, &mira()).unwrap();
        assert_eq!(ready_at(Some(&dir)), Ok(()));
    }

    #[test]
    fn knows_when_agy_has_lost_a_conversation() {
        let home = temp_dir("gone");
        let conversations = home.join(".gemini/antigravity-cli/conversations");
        // No conversations directory: nothing known.
        assert!(!conversation_gone(&home, "c1"));
        std::fs::create_dir_all(&conversations).unwrap();
        assert!(conversation_gone(&home, "c1"));
        std::fs::write(conversations.join("c1.db"), "").unwrap();
        assert!(!conversation_gone(&home, "c1"));
        assert!(conversation_gone(&home, "c2"));
    }

    #[test]
    fn reads_each_event_of_the_payload() {
        let report = |payload: serde_json::Value| hook_report(&payload);
        let id = "ec33ebf9-0cba-4100-8142-c61503f6c587";
        assert_eq!(
            report(json!({ "hookEventName": "SessionStart", "conversationId": id, "modelName": "auto", "cwd": "/x" })),
            Some(HookReport { event: "session-start", session: Some(id.into()), model: Some("auto".into()) })
        );
        for (name, event) in [("PreInvocation", "prompt-submit"), ("Stop", "stop")] {
            let got = report(json!({ "hookEventName": name, "conversationId": id, "modelName": "" })).unwrap();
            assert_eq!(got, HookReport { event, session: Some(id.into()), model: None }, "{name}");
        }
        let stop = |reason: &str| report(json!({ "hookEventName": "Stop", "terminationReason": reason })).unwrap().event;
        assert_eq!(stop("ERROR"), "stop-failure");
        assert_eq!(stop("NO_TOOL_CALL"), "stop");
        assert_eq!(stop("USER_CANCELED"), "stop");

        // Not ours to report, or not a payload.
        assert_eq!(report(json!({ "hookEventName": "PreToolUse", "conversationId": id })), None);
        assert_eq!(report(json!({ "hookEventName": "PostToolUse", "conversationId": id })), None);
        assert_eq!(report(json!({ "hookEventName": "PostInvocation" })), None);
        assert_eq!(report(json!({})), None);
        assert_eq!(report(json!("x")), None);
        // An id is typed into a shell on restore.
        for bad in ["a; rm -rf ~", "$(x)", ""] {
            let got = report(json!({ "hookEventName": "Stop", "conversationId": bad })).unwrap();
            assert_eq!(got.session, None, "{bad:?}");
        }
    }
}
