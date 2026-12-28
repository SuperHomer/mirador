//! An agent's trail, end to end: what it did, read from its own transcript
//! through `mira agent trail`. The fake `claude` writes a transcript in
//! Claude Code's shape and names it with its hooks, as Claude Code does;
//! the fake `codex` holds a rollout open, as Codex does. Skipped unless
//! `MIRA_E2E=1`.

use std::time::Duration;

use cmux_e2e::{e2e, Sandbox};
use cmux_protocol::Request;

const LONG: Duration = Duration::from_secs(45);

#[test]
fn an_agent_s_trail_shows_what_it_did() {
    e2e!();
    let mut sb = Sandbox::new("trail");
    sb.set_env("E2E_TURN_MS", "500");
    sb.write(".mirador/roles/dev.md", "---\nmodel: opus\n---\nYou build.\n");
    sb.write(".mirador/roles/coder.md", "---\nharness: codex\nmodel: gpt-5\n---\nYou code.\n");
    sb.write(
        ".mirador/teams/pair.md",
        "---\nmembers:\n  - role: dev\n    lead: true\n  - role: coder\n---\nShip small.\n",
    );
    sb.launch();
    let shell = sb.first_pane();
    sb.call(Request::TeamStart { title: None, skills: None, team: "pair".into(), task: None, pane_id: Some(shell.clone()), host: None, dir: None, on: None, cwd: None });
    sb.wait_for("the dev", LONG, || sb.member("dev"));
    let dev = sb.member("dev").and_then(|m| m["pane"].as_str().map(String::from)).unwrap();
    sb.wait_for("the dev's session", LONG, || sb.events("hooked", &dev).into_iter().next());
    let coder = sb.member("coder").and_then(|m| m["pane"].as_str().map(String::from)).unwrap();

    // Before its first turn there is nothing to show, and that is no error.
    let (code, out, err) = sb.mira(Some(&shell), &["agent", "trail", "--pane", &dev]);
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with('('), "{out}");

    let (code, _, err) = sb.mira(Some(&shell), &["agent", "send", &dev, "--wait", "--timeout", "40", "trail-check please"]);
    assert_eq!(code, 0, "{err}");

    // The turn's prompt, then its one action: a Bash call that worked,
    // with its id for --detail. By name from a teammate, as `agent send`
    // finds it.
    let (code, out, err) = sb.mira(Some(&coder), &["agent", "trail", "dev"]);
    assert_eq!(code, 0, "{err}");
    let action = out.lines().find(|l| l.contains("Bash")).unwrap_or_else(|| panic!("no Bash action in:\n{out}"));
    assert!(out.contains("trail-check please"), "the turn's prompt:\n{out}");
    assert!(action.contains("✓") && action.contains("echo trail-check please"), "{action}");
    let id = action.rsplit_once('[').and_then(|(_, rest)| rest.strip_suffix(']')).expect("an id");

    // Its input and output in full, by that id.
    let (code, detail, err) = sb.mira(Some(&shell), &["agent", "trail", "--pane", &dev, "--detail", id]);
    assert_eq!(code, 0, "{err}");
    assert!(detail.starts_with(&format!("Bash  {id}")), "{detail}");
    let output = detail.split_once("--- output\n").map(|(_, o)| o).expect("an output section");
    assert!(output.starts_with("trail-check please"), "{detail}");
    let (code, _, err) = sb.mira(Some(&coder), &["agent", "trail", "dev", "--detail", "toolu_none"]);
    assert_ne!(code, 0);
    assert!(err.contains("no action toolu_none"), "{err}");

    // A command that fails: ✗ with its exit code, its detail an error.
    let (code, _, err) = sb.mira(Some(&shell), &["agent", "send", &dev, "--wait", "--timeout", "40", "build it !fail"]);
    assert_eq!(code, 0, "{err}");
    let out = sb.mira(Some(&shell), &["agent", "trail", "--pane", &dev]).1;
    let failed = out.lines().find(|l| l.contains("build it") && l.contains('[')).unwrap_or_else(|| panic!("no failed action in:\n{out}"));
    assert!(failed.contains("✗") && failed.contains("(exit 1)"), "{failed}");
    let id = failed.rsplit_once('[').and_then(|(_, rest)| rest.strip_suffix(']')).expect("an id");
    let detail = sb.mira(Some(&shell), &["agent", "trail", "--pane", &dev, "--detail", id]).1;
    assert!(detail.contains("--- output (error)\nExit code 1"), "{detail}");

    // A Codex agent's trail is the rollout it holds open.
    let trail = |pane: &str| sb.mira(Some(&shell), &["agent", "trail", "--pane", pane]).1;
    let shows = |pane: &str, what: &str| sb.wait_for(what, LONG, || Some(trail(pane)).filter(|t| t.contains(what)));
    sb.mira(Some(&shell), &["agent", "send", &coder, "codex-check"]);
    let first = shows(&coder, "echo codex-check");
    assert!(first.contains("✓ CommandExecution"), "{first}");

    // `/new` starts another rollout in the same process: the trail follows.
    sb.mira(Some(&shell), &["agent", "send", &coder, "/new"]);
    sb.wait_for("the new session", LONG, || sb.events("message", &coder).iter().any(|m| m["text"] == "/new").then_some(()));
    sb.mira(Some(&shell), &["agent", "send", &coder, "after-new"]);
    let second = shows(&coder, "echo after-new");
    assert!(!second.contains("codex-check"), "the old session's turn:\n{second}");
    let id = second.lines().find(|l| l.contains("after-new") && l.contains('[')).and_then(|l| l.rsplit_once('['))
        .and_then(|(_, rest)| rest.strip_suffix(']')).expect("an id").to_string();

    // Both agents exit; what they last wrote stays their pane's trail,
    // and each action's detail with it, once the pane is no agent's.
    for pane in [&coder, &dev] {
        sb.mira(Some(&shell), &["agent", "send", pane, "/exit"]);
        sb.wait_for("the agent to exit", LONG, || sb.events("exit", pane).into_iter().next());
        sb.wait_for("the pane to be no agent's", LONG, || {
            let agents = sb.call(Request::AgentList);
            (!agents["agents"].as_array().unwrap().iter().any(|a| a["paneId"] == pane.as_str())).then_some(())
        });
    }
    assert!(trail(&coder).contains("echo after-new"), "{}", trail(&coder));
    assert!(trail(&dev).contains("echo trail-check please"), "{}", trail(&dev));
    let (code, detail, err) = sb.mira(Some(&shell), &["agent", "trail", "--pane", &coder, "--detail", &id]);
    assert_eq!(code, 0, "{err}");
    assert!(detail.contains("--- output\nafter-new"), "{detail}");
}

/// What a Claude Code agent spent, from the usage its transcript records,
/// through `mira agent activity`: each turn of the fake `claude` costs
/// $0.00114 at Opus 5.5's list prices.
#[test]
fn an_agent_s_activity_says_what_it_cost() {
    e2e!();
    let mut sb = Sandbox::new("cost");
    sb.set_env("E2E_TURN_MS", "300");
    sb.launch();
    let shell = sb.first_pane();
    let agent = sb
        .request(Request::AgentNew { role: None, harness: None, title: None, task: None, target: None, pane_id: Some(shell.clone()), host: None, dir: None, on: None })
        .map(|v| v["paneId"].as_str().unwrap().to_string())
        .unwrap();
    sb.wait_for("its session", LONG, || sb.events("hooked", &agent).into_iter().next());
    for n in 1..=2 {
        let (code, _, err) = sb.mira(Some(&shell), &["agent", "send", &agent, "--wait", "--timeout", "40", &format!("turn {n}")]);
        assert_eq!(code, 0, "{err}");
    }

    let (code, out, err) = sb.mira(Some(&shell), &["--json", "agent", "activity", "--pane", &agent]);
    assert_eq!(code, 0, "{err}");
    let activity: serde_json::Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
    let session = &activity["session"];
    let cost = session["costUsd"].as_f64().unwrap_or_else(|| panic!("no cost in {out}"));
    assert!((cost - 2.0 * 0.00114).abs() < 1e-9, "{cost}");
    assert_eq!(session["unpriced"], false, "{out}");

    let (code, out, err) = sb.mira(Some(&shell), &["agent", "activity", "--pane", &agent]);
    assert_eq!(code, 0, "{err}");
    let line = out.lines().find(|l| l.starts_with("session")).unwrap_or_else(|| panic!("no session line in:\n{out}"));
    assert!(line.contains("$0.0023"), "{line}");
    assert!(out.lines().any(|l| l.starts_with("cost      $0.0023  at API list prices")), "{out}");
}

/// An agent whose turn ended with a shell left in the background (#336):
/// a status of its own, `background`, waiting on that shell, by what it
/// runs, until the shell's notification comes; and a wait on it ends
/// saying so, exit 4, rather than as finished (#376).
#[test]
fn an_agent_says_which_background_shells_it_waits_on() {
    e2e!();
    let mut sb = Sandbox::new("bgshell");
    sb.set_env("E2E_TURN_MS", "200");
    sb.launch();
    let shell = sb.first_pane();
    let (code, out, err) = sb.mira(Some(&shell), &["agent", "new"]);
    assert_eq!(code, 0, "{err}");
    let pane = out.trim().to_string();
    sb.wait_for("the agent's session", LONG, || sb.events("hooked", &pane).into_iter().next());
    let me = || {
        let agents = sb.call(Request::AgentList)["agents"].as_array().cloned().unwrap_or_default();
        agents.into_iter().find(|a| a["paneId"] == pane.as_str())
    };

    let (code, _, err) = sb.mira(Some(&shell), &["agent", "send", &pane, "--wait", "--timeout", "40", "!bg Run the tests"]);
    assert_eq!(code, 4, "{err}");
    assert!(err.contains("is waiting on 1 background shell: Run the tests"), "{err}");
    let agent = sb.wait_for("the shell it waits on", LONG, || me().filter(|a| a["background"].as_array().is_some_and(|b| !b.is_empty())));
    assert_eq!(agent["status"], "background", "{agent}");
    let shells = agent["background"].as_array().unwrap();
    assert_eq!(shells.len(), 1, "{agent}");
    assert_eq!(shells[0]["summary"], "Run the tests", "{agent}");
    let listed = sb.mira(Some(&shell), &["agent", "list"]).1;
    let line = listed.lines().find(|l| l.starts_with(pane.as_str())).unwrap_or_else(|| panic!("{listed}"));
    assert!(line.contains("background") && line.contains("waiting on 1 background shell: Run the tests"), "{line}");

    // Compacting starts the session again in the same process, the shell
    // still running: it is still waited on after the next turn.
    let compacted = sb.events("turn-done", &pane).len() + 1;
    let (code, _, err) = sb.mira(Some(&shell), &["agent", "send", &pane, "--wait", "--timeout", "40", "go on !compact"]);
    assert_eq!(code, 4, "{err}");
    sb.wait_for("the turn after compacting", LONG, || (sb.events("turn-done", &pane).len() >= compacted).then_some(()));
    let agent = me().unwrap();
    assert_eq!(agent["status"], "background", "{agent}");
    assert_eq!(agent["background"][0]["summary"], "Run the tests", "the shell survives compacting: {agent}");

    // The shell's end wakes it, and once that turn is over it waits on nothing.
    let (code, _, err) = sb.mira(Some(&shell), &["agent", "send", &pane, "--wait", "--timeout", "40", "!bgdone"]);
    assert_eq!(code, 0, "{err}");
    let agent = sb.wait_for("no shell left", LONG, || me().filter(|a| a["background"].as_array().is_some_and(Vec::is_empty)));
    assert_eq!(agent["status"], "idle", "{agent}");
}

/// An agent's background shells are listed while it works, not only once
/// its turn ends (#397): one it starts mid-turn, one still running in a
/// later turn, and no longer one that ends mid-turn.
#[test]
fn a_working_agent_says_which_background_shells_it_has() {
    e2e!();
    let mut sb = Sandbox::new("bgwork");
    // Long enough for the poller (2s) to read several times in a turn.
    sb.set_env("E2E_TURN_MS", "8000");
    sb.launch();
    let shell = sb.first_pane();
    let (code, out, err) = sb.mira(Some(&shell), &["agent", "new"]);
    assert_eq!(code, 0, "{err}");
    let pane = out.trim().to_string();
    sb.wait_for("the agent's session", LONG, || sb.events("hooked", &pane).into_iter().next());
    // Its status and its shells, from one reply: listed *while* working.
    let has = |status: &str, shells: &[&str]| {
        let agents = sb.call(Request::AgentList)["agents"].as_array().cloned().unwrap_or_default();
        let me = agents.into_iter().find(|a| a["paneId"] == pane.as_str())?;
        let listed: Vec<&str> = me["background"].as_array()?.iter().filter_map(|b| b["summary"].as_str()).collect();
        (me["status"] == status && listed == shells).then_some(())
    };
    let send = |message: &str| {
        let (code, _, err) = sb.mira(Some(&shell), &["agent", "send", &pane, message]);
        assert_eq!(code, 0, "{err}");
    };

    send("!bg Run the tests");
    sb.wait_for("the shell, mid-turn", LONG, || has("working", &["Run the tests"]));
    // The table names shells only for one that waits on them.
    let listed = sb.mira(Some(&shell), &["agent", "list"]).1;
    let line = listed.lines().find(|l| l.starts_with(pane.as_str())).unwrap_or_else(|| panic!("{listed}"));
    assert!(!(line.contains("working") && line.contains("waiting on")), "{line}");
    sb.wait_for("the turn's end, the shell still running", LONG, || has("background", &["Run the tests"]));

    send("carry on");
    sb.wait_for("the shell, in the next turn", LONG, || has("working", &["Run the tests"]));
    sb.wait_for("that turn's end", LONG, || has("background", &["Run the tests"]));

    send("!bgdone");
    sb.wait_for("the shell's end, mid-turn", LONG, || has("working", &[]));
    sb.wait_for("the last turn's end", LONG, || has("idle", &[]));
}

/// The person stops an idle agent's shells: Claude Code writes it to the
/// transcript, with no turn and no hook, and it stops waiting on them.
#[test]
fn a_shell_the_person_stops_is_no_longer_waited_on() {
    e2e!();
    let mut sb = Sandbox::new("bgstop");
    sb.set_env("E2E_TURN_MS", "200");
    sb.launch();
    let shell = sb.first_pane();
    let (code, out, err) = sb.mira(Some(&shell), &["agent", "new"]);
    assert_eq!(code, 0, "{err}");
    let pane = out.trim().to_string();
    sb.wait_for("the agent's session", LONG, || sb.events("hooked", &pane).into_iter().next());
    // Its status and the shells it waits on.
    let waits_on = |status: &str, shells: &[&str]| {
        let agents = sb.call(Request::AgentList)["agents"].as_array().cloned().unwrap_or_default();
        let me = agents.into_iter().find(|a| a["paneId"] == pane.as_str())?;
        let listed: Vec<&str> = me["background"].as_array()?.iter().filter_map(|b| b["summary"].as_str()).collect();
        (me["status"] == status && listed == shells).then_some(())
    };

    for message in ["!bg Serve the app", "!bg Run the tests"] {
        let (code, _, err) = sb.mira(Some(&shell), &["agent", "send", &pane, "--wait", "--timeout", "40", message]);
        assert_eq!(code, 4, "{err}");
    }
    sb.wait_for("both shells", LONG, || waits_on("background", &["Serve the app", "Run the tests"]));

    let (code, _, err) = sb.mira(Some(&shell), &["agent", "send", &pane, "!bgstop"]);
    assert_eq!(code, 0, "{err}");
    sb.wait_for("only the first shell", LONG, || waits_on("background", &["Serve the app"]));

    let (code, _, err) = sb.mira(Some(&shell), &["agent", "send", &pane, "!bgstop"]);
    assert_eq!(code, 0, "{err}");
    sb.wait_for("no shell left", LONG, || waits_on("idle", &[]));
}
