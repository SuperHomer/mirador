//! Handoffs, end to end: one agent typing work into another, and waiting
//! for it (#120). Through the real `mira` CLI, as an agent would run it:
//! `wait` and its exit codes live there. Skipped unless `MIRA_E2E=1`.

use std::time::Duration;

use cmux_e2e::{e2e, Sandbox};
use cmux_protocol::Request;

const LONG: Duration = Duration::from_secs(45);

fn pane_of(sb: &Sandbox, name: &str) -> String {
    sb.member(name).and_then(|m| m["pane"].as_str().map(String::from)).expect(name)
}

fn send(sb: &Sandbox, from: &str, to: &str, message: &str) -> Result<serde_json::Value, String> {
    sb.request(Request::AgentSend { now: false, title: None,
        to: to.into(),
        message: message.into(),
        pane_id: Some(from.into()),
        force: false,
        card: None,
    })
}

#[test]
fn agents_hand_each_other_work() {
    e2e!();
    let mut sb = Sandbox::new("handoff");
    sb.set_env("E2E_TURN_MS", "1500");
    sb.write(".mirador/roles/planner.md", "---\nmodel: opus\n---\nYou plan.\n");
    sb.write(".mirador/roles/reviewer.md", "---\nmodel: haiku\n---\nYou review.\n");
    sb.write(
        ".mirador/teams/squad.md",
        "---\nmembers:\n  - role: planner\n    lead: true\n  - role: reviewer\n    count: 2\n---\nShip small.\n",
    );
    sb.launch();
    let shell = sb.first_pane();
    sb.call(Request::TeamStart { title: None, skills: None, team: "squad".into(), task: None, pane_id: Some(shell.clone()), host: None, dir: None, on: None, cwd: None });
    sb.wait_for("the planner", LONG, || sb.member("planner"));
    let planner = pane_of(&sb, "planner");
    let r1 = pane_of(&sb, "reviewer-1");
    let r2 = pane_of(&sb, "reviewer-2");
    for pane in [&planner, &r1, &r2] {
        sb.wait_for("each member's session", LONG, || sb.events("hooked", pane).into_iter().next());
    }

    // reviewer-1 hands the planner a message of several lines, and waits
    // for the turn it starts to end.
    let (code, _, err) = sb.mira(
        Some(&r1),
        &["agent", "send", "planner", "--wait", "--timeout", "40", "Review done.\n1. tests\n2. naming"],
    );
    assert_eq!(code, 0, "send --wait: {err}");
    assert!(err.contains("planner finished"), "{err}");
    let got = sb.events("message", &planner);
    assert_eq!(
        got.last().and_then(|m| m["text"].as_str()),
        Some("[message from reviewer-1, via mira agent send]\nReview done.\n1. tests\n2. naming"),
        "one message, every line, headed with who sent it"
    );
    // Ended on the turn's stop: told already, and the fake logs its turn
    // done once that hook has returned.
    let planner_now = sb.member("planner").map(|m| m["status"].clone());
    assert_eq!(planner_now, Some(serde_json::json!("idle")), "the wait ended before the turn's stop");
    sb.wait_for("the turn logged done", LONG, || (sb.events("turn-done", &planner).len() == 1).then_some(()));

    // What must never be typed into.
    let ambiguous = send(&sb, &r1, "reviewer", "hi").unwrap_err();
    assert!(ambiguous.contains("reviewer-1, reviewer-2"), "{ambiguous}");
    let shell_err = send(&sb, &r1, &shell, "touch /tmp/should-not-exist").unwrap_err();
    assert!(shell_err.contains("runs no agent"), "{shell_err}");
    let me = send(&sb, &r1, "reviewer-1", "hi").unwrap_err();
    assert!(me.contains("cannot message itself"), "{me}");
    let elsewhere = send(&sb, &shell, "planner", "hi").unwrap_err();
    assert!(elsewhere.contains("no agent `planner` in this tab"), "{elsewhere}");

    // A permission prompt: a wait begun before it ends with 2, and a
    // message is refused until forced.
    let waiter = {
        let mira = sb.mira_command(Some(&r1), &["agent", "wait", "reviewer-2", "--timeout", "40"]);
        std::thread::spawn(move || {
            let mut mira = mira;
            mira.output().map(|o| o.status.code())
        })
    };
    sb.wait_for("the wait to begin", LONG, || {
        cmux_e2e::process_running("mira agent wait reviewer-2 --timeout 40$").then_some(())
    });
    send(&sb, &r1, "reviewer-2", "please !ask before you push").unwrap();
    let code = waiter.join().unwrap().unwrap();
    assert_eq!(code, Some(2), "a wait ends with 2 on a permission prompt");
    let refused = send(&sb, &r1, "reviewer-2", "are you there?").unwrap_err();
    assert!(refused.contains("waiting on a person"), "{refused}");
    sb.request(Request::AgentSend { now: false, title: None,
        to: "reviewer-2".into(),
        message: "yes, go ahead".into(),
        pane_id: Some(r1.clone()),
        force: true,
        card: None,
    })
    .unwrap();
    sb.wait_for("the forced message", LONG, || {
        sb.events("message", &r2).into_iter().find(|m| m["text"].as_str().is_some_and(|t| t.ends_with("yes, go ahead")))
    });

    // Nothing happening: a wait gives up with 124.
    let (code, _, _) = sb.mira(Some(&r1), &["agent", "wait", "planner", "--timeout", "2"]);
    assert_eq!(code, 124);
    assert!(!std::path::Path::new("/tmp/should-not-exist").exists());
}

/// The sender a message's header names: what its recipient replies to.
fn header_from(text: &str) -> &str {
    text.strip_prefix("[message from ").and_then(|t| t.split_once(", via mira agent send]")).map(|(from, _)| from).unwrap_or("")
}

/// An agent outside a team's tab reaches its members as `<team>/<name>`;
/// a bare name still looks only in the sender's own tab. A message across
/// tabs names its sender the way its recipient can reply to.
#[test]
fn another_tabs_team_is_reached_by_team_and_name() {
    e2e!();
    let mut sb = Sandbox::new("crosstab");
    sb.write(".mirador/roles/planner.md", "---\nmodel: opus\n---\nYou plan.\n");
    sb.write(".mirador/roles/dev.md", "---\nmodel: haiku\n---\nYou build.\n");
    sb.write(".mirador/roles/reviewer.md", "---\nmodel: haiku\n---\nYou review.\n");
    sb.write(".mirador/teams/squad.md", "---\nmembers:\n  - role: planner\n    lead: true\n  - role: dev\n---\nShip small.\n");
    sb.write(".mirador/teams/gate.md", "---\nmembers:\n  - role: reviewer\n    lead: true\n---\nCheck it.\n");
    sb.launch();
    let shell = sb.first_pane();
    let start_squad = |sb: &Sandbox| -> String {
        let started = sb.call(Request::TeamStart { title: None, skills: None, team: "squad".into(), task: None, pane_id: Some(shell.clone()), host: None, dir: None, on: None, cwd: None });
        started["tabId"].as_str().unwrap().to_string()
    };
    let squad_tab = start_squad(&sb);
    sb.wait_for("the planner", LONG, || sb.member("planner"));
    let planner = pane_of(&sb, "planner");
    sb.wait_for("the planner's session", LONG, || sb.events("hooked", &planner).into_iter().next());
    // A plain agent beside the first shell: in its tab, not the team's.
    let loner = sb.call(Request::AgentNew {
        role: None,
        harness: None,
        title: None,
        task: None,
        target: None,
        pane_id: Some(shell.clone()),
        host: None,
        dir: None,
        on: None,
    })["paneId"]
        .as_str()
        .unwrap()
        .to_string();

    send(&sb, &loner, "squad/planner", "from the other tab").unwrap();
    let got = sb.wait_for("the message, to the planner", LONG, || {
        sb.events("message", &planner).into_iter().find(|m| m["text"].as_str().is_some_and(|t| t.ends_with("from the other tab")))
    });
    // A tab with no team: the loner is named by its pane id.
    assert_eq!(header_from(got["text"].as_str().unwrap()), loner, "{got}");
    // `agent wait` finds it the same way, through the CLI.
    let (code, _, err) = sb.mira(Some(&loner), &["agent", "wait", "squad/planner", "--timeout", "2"]);
    // Its turn may still be running (0) or long over (124); a name it
    // could not find would be neither.
    assert!(code == 0 || code == 124, "wait squad/planner: {code} {err}");

    // A card for a member goes on the team's board, not the sender's.
    let card = sb.call(Request::TaskAdd {
        title: "chart for the other tab".into(),
        to: Some("squad/dev".into()),
        pane_id: Some(loner.clone()),
        description: None,
    })["cardId"]
        .as_str()
        .unwrap()
        .to_string();
    let board = |pane: &str| -> Vec<String> {
        let cards = sb.call(Request::TaskList { all: false, pane_id: Some(pane.into()) });
        cards["cards"].as_array().unwrap().iter().filter_map(|c| c["id"].as_str().map(String::from)).collect()
    };
    let dev = pane_of(&sb, "dev");
    assert!(board(&dev).contains(&card), "not on the team's board: {:?}", board(&dev));
    assert!(!board(&loner).contains(&card), "on the sender's board too");
    let cards = sb.call(Request::TaskList { all: false, pane_id: Some(dev.clone()) });
    let filed = cards["cards"].as_array().unwrap().iter().find(|c| c["id"] == card.as_str()).unwrap().clone();
    assert_eq!(filed["from"], loner.as_str(), "the card names its writer as the dev's tab can reach it");

    let bare = send(&sb, &loner, "planner", "hi").unwrap_err();
    assert!(bare.contains("no agent `planner` in this tab") && bare.contains("`<team>/<name>`"), "{bare}");
    let no_team = send(&sb, &loner, "nope/planner", "hi").unwrap_err();
    assert_eq!(no_team, "no team `nope` is running (there are: squad)");
    let no_member = send(&sb, &loner, "squad/gate", "hi").unwrap_err();
    assert!(no_member.starts_with("team `squad` has no agent `gate` (there are: "), "{no_member}");

    // Between two teams' tabs: the header is `<team>/<name>`, and that
    // exact string, sent back, reaches the sender.
    sb.call(Request::TeamStart { title: None, skills: None, team: "gate".into(), task: None, pane_id: Some(shell.clone()), host: None, dir: None, on: None, cwd: None });
    sb.wait_for("the reviewer", LONG, || sb.member("reviewer"));
    let reviewer = pane_of(&sb, "reviewer");
    for pane in [&dev, &reviewer] {
        sb.wait_for("its session", LONG, || sb.events("hooked", pane).into_iter().next());
    }
    send(&sb, &dev, "gate/reviewer", "please check the chart").unwrap();
    let got = sb.wait_for("the message, to the reviewer", LONG, || {
        sb.events("message", &reviewer).into_iter().find(|m| m["text"].as_str().is_some_and(|t| t.ends_with("please check the chart")))
    });
    let from = header_from(got["text"].as_str().unwrap()).to_string();
    assert_eq!(from, "squad/dev", "{got}");
    send(&sb, &reviewer, &from, "looks good").unwrap();
    let back = sb.wait_for("the reply, to the dev", LONG, || {
        sb.events("message", &dev).into_iter().find(|m| m["text"].as_str().is_some_and(|t| t.ends_with("looks good")))
    });
    assert_eq!(header_from(back["text"].as_str().unwrap()), "gate/reviewer", "{back}");

    // A second squad: `squad/<name>` could mean either tab, so it is
    // refused, and a squad member signs with its pane id instead.
    let again = start_squad(&sb);
    let twice = send(&sb, &loner, "squad/planner", "hi").unwrap_err();
    assert!(
        twice.contains("team `squad` is running in more than one tab") && twice.contains(&squad_tab) && twice.contains(&again),
        "{twice}"
    );
    send(&sb, &dev, "gate/reviewer", "one more look").unwrap();
    let got = sb.wait_for("the second message, to the reviewer", LONG, || {
        sb.events("message", &reviewer).into_iter().find(|m| m["text"].as_str().is_some_and(|t| t.ends_with("one more look")))
    });
    assert_eq!(header_from(got["text"].as_str().unwrap()), dev, "{got}");
}

/// A message sent the moment an agent is started — `mira agent new` then
/// `mira agent send`, as a lead does — waits for the agent to be running.
/// Typed at once, it went to the pane's shell, still to type the agent's
/// command in, and ran there as a command (CI, #159).
#[test]
fn a_message_sent_before_its_agent_is_up_waits_for_it() {
    e2e!();
    let mut sb = Sandbox::new("sendearly");
    // A slow shell: its terminal runs for seconds before the agent's
    // command is typed in, as on a loaded machine.
    std::fs::write(sb.home.join(".zshrc"), "sleep 3\n").unwrap();
    sb.launch();
    let first = sb.first_pane();
    let pane = sb.call(Request::AgentNew {
        role: None,
        harness: None,
        title: None,
        task: None,
        target: None,
        pane_id: Some(first.clone()),
        host: None,
        dir: None,
        on: None,
    })["paneId"]
        .as_str()
        .unwrap()
        .to_string();
    // Its terminal running, its shell still in `.zshrc`: where CI sent.
    sb.type_into(&pane, "");
    send(&sb, &first, &pane, "hello early").unwrap();
    sb.wait_for("the message, to the agent", LONG, || {
        sb.events("message", &pane).into_iter().find(|m| m["text"] == "hello early")
    });
    let screen = sb.screen(&pane).unwrap_or_default();
    assert!(!screen.contains("command not found"), "the shell ran it:\n{screen}");
}

/// An agent showing a dialog no hook reports — Codex's update prompt, an
/// approval, Claude Code's own questions — is not typed into: the Enter
/// after a message, or after `/clear`, would pick the selected option. In
/// a live run it accepted Codex's "Update now".
#[test]
fn an_agent_showing_a_menu_is_not_typed_into() {
    e2e!();
    let mut sb = Sandbox::new("sendmenu");
    sb.launch();
    let first = sb.first_pane();
    let pane = sb.call(Request::AgentNew {
        role: None,
        harness: None,
        title: None,
        task: None,
        target: None,
        pane_id: Some(first.clone()),
        host: None,
        dir: None,
        on: None,
    })["paneId"]
        .as_str()
        .unwrap()
        .to_string();
    sb.wait_for("its session", LONG, || sb.events("hooked", &pane).into_iter().next());
    send(&sb, &first, &pane, "!menu").unwrap();
    sb.wait_for("the menu", LONG, || sb.screen(&pane).filter(|s| s.contains("❯ 1. Yes")));
    let before = sb.events("message", &pane).len();

    let refused = send(&sb, &first, &pane, "go on").unwrap_err();
    assert!(refused.contains("showing a choice") && refused.contains("`❯ 1. Yes`"), "{refused}");
    let clear = |force| sb.request(Request::AgentClear { name: Some(pane.clone()), pane_id: Some(first.clone()), force });
    let refused = clear(false).unwrap_err();
    assert!(refused.contains("showing a choice") && refused.contains("`❯ 1. Yes`"), "{refused}");

    // Forced, each goes through — and is all the agent ever got.
    sb.request(Request::AgentSend { now: false,
        title: None,
        to: pane.clone(),
        message: "yes, go ahead".into(),
        pane_id: Some(first.clone()),
        force: true,
        card: None,
    })
    .unwrap();
    clear(true).unwrap();
    let got: Vec<String> = sb.wait_for("the forced two", LONG, || {
        let texts: Vec<String> = sb.events("message", &pane)[before..]
            .iter()
            .map(|m| m["text"].as_str().unwrap_or_default().to_string())
            .collect();
        (texts.len() >= 2).then_some(texts)
    });
    assert_eq!(got, ["yes, go ahead", "/clear"]);
}

/// An agent with no input box yet is not typed into: Codex without a
/// login shows its logo and waits for a key, and a message sent then
/// dismissed it, its Enter landing on the login menu that replaced it.
/// Only once the input box is up does a message go in as one.
#[test]
fn an_agent_with_no_input_box_is_not_typed_into() {
    e2e!();
    let mut sb = Sandbox::new("sendwelcome");
    sb.set_env("E2E_WELCOME", "1");
    sb.launch();
    let first = sb.first_pane();
    let pane = sb.call(Request::AgentNew {
        role: None,
        harness: None,
        title: None,
        task: None,
        target: None,
        pane_id: Some(first.clone()),
        host: None,
        dir: None,
        on: None,
    })["paneId"]
        .as_str()
        .unwrap()
        .to_string();
    sb.wait_for("its session", LONG, || sb.events("hooked", &pane).into_iter().next());
    sb.wait_for("the welcome", LONG, || sb.screen(&pane).filter(|s| s.contains("Press any key")));

    // Untimed first: before its 10 s wait for an input box, a send or a
    // clear also waits until the app has seen the agent's process running
    // (`handoff::wait_started`), which comes with the next poll, up to 2 s
    // and a process scan later. The hook above does not need that poll, so
    // timing the first call counted that wait too: 12.17 s on a slow
    // runner. Once one call has been through it, the next waits only for
    // the input box.
    let clear = |force| sb.request(Request::AgentClear { name: Some(pane.clone()), pane_id: Some(first.clone()), force });
    let refused = clear(false).unwrap_err();
    assert!(refused.contains("no input box"), "{refused}");
    let asked = std::time::Instant::now();
    let refused = send(&sb, &first, &pane, "hello").unwrap_err();
    let took = asked.elapsed();
    assert!(refused.contains("no input box"), "{refused}");
    // The wait is 10 s, and no read of the screen outlives it.
    assert!(took >= Duration::from_secs(10) && took < Duration::from_secs(12), "refused after {took:?}");
    assert_eq!(sb.events("message", &pane).len(), 0, "nothing reached it");

    // Forced, it goes through — and, as a key would, dismisses the welcome.
    sb.request(Request::AgentSend { now: false,
        title: None,
        to: pane.clone(),
        message: "hello anyway".into(),
        pane_id: Some(first.clone()),
        force: true,
        card: None,
    })
    .unwrap();
    sb.wait_for("the forced message", LONG, || {
        sb.events("message", &pane).into_iter().find(|m| m["text"] == "hello anyway")
    });
    // Its input box up, a message goes in unforced.
    send(&sb, &first, &pane, "now for real").unwrap();
    sb.wait_for("the message", LONG, || sb.events("message", &pane).into_iter().find(|m| m["text"] == "now for real"));
}

/// A team of a Pi and an OpenCode member hand each other work by name,
/// each message going into the other's input box (drawn as each draws
/// it) and arriving whole, and each clears the other with `/new`.
#[test]
fn pi_and_opencode_members_send_to_each_other_and_clear() {
    e2e!();
    let mut sb = Sandbox::new("piocsend");
    sb.write(".mirador/roles/builder.md", "---\nharness: pi\n---\nYou build.\n");
    sb.write(".mirador/roles/helper.md", "---\nharness: opencode\n---\nYou help.\n");
    sb.write(
        ".mirador/teams/duo.md",
        "---\nmembers:\n  - role: builder\n    lead: true\n  - role: helper\n---\nShip small.\n",
    );
    sb.launch();
    let first = sb.first_pane();
    sb.call(Request::TeamStart { title: None, skills: None, team: "duo".into(), task: None, pane_id: Some(first), host: None, dir: None, on: None, cwd: None });
    let builder = sb.wait_for("the builder", LONG, || sb.member("builder").and_then(|m| m["pane"].as_str().map(String::from)));
    let helper = sb.wait_for("the helper", LONG, || sb.member("helper").and_then(|m| m["pane"].as_str().map(String::from)));
    // Listed before their terminals start: a send then is refused.
    sb.nth_start(&builder, 1);
    sb.nth_start(&helper, 1);
    let got = |pane: &str| -> Vec<String> {
        sb.events("message", pane).iter().map(|m| m["text"].as_str().unwrap_or_default().to_string()).collect()
    };
    let ok = |from: &str, args: &[&str]| {
        let (code, out, err) = sb.mira(Some(from), args);
        assert_eq!(code, 0, "{args:?}: {out}{err}");
    };

    ok(&builder, &["agent", "send", "helper", "check the build"]);
    sb.wait_for("the helper's echo", LONG, || sb.screen(&helper).filter(|s| s.contains("got: [message from builder")));
    ok(&helper, &["agent", "send", "builder", "it is green"]);
    sb.wait_for("the builder's echo", LONG, || sb.screen(&builder).filter(|s| s.contains("got: [message from helper")));
    // One message each, its header and its text together.
    sb.wait_for("both messages", LONG, || (got(&helper).len() == 1 && got(&builder).len() == 1).then_some(()));
    assert_eq!(got(&helper), ["[message from builder, via mira agent send]\ncheck the build"]);
    assert_eq!(got(&builder), ["[message from helper, via mira agent send]\nit is green"]);

    ok(&builder, &["agent", "clear", "helper"]);
    ok(&helper, &["agent", "clear", "builder"]);
    sb.wait_for("each cleared", LONG, || (got(&helper).len() == 2 && got(&builder).len() == 2).then_some(()));
    assert_eq!((got(&helper)[1].as_str(), got(&builder)[1].as_str()), ("/new", "/new"));
}

/// An agy member and a Pi member hand each other work; `wait` ends when
/// agy's hooks say its turn did; and a clear (`/clear`) moves agy to a new
/// conversation, whose start its hook records.
#[test]
fn an_agy_member_sends_waits_and_clears() {
    e2e!();
    let mut sb = Sandbox::new("agysend");
    sb.set_env("E2E_TURN_MS", "1500");
    sb.write(".mirador/roles/scout.md", "---\nharness: antigravity\n---\nYou scout.\n");
    sb.write(".mirador/roles/builder.md", "---\nharness: pi\n---\nYou build.\n");
    sb.write(
        ".mirador/teams/duo.md",
        "---\nmembers:\n  - role: scout\n    lead: true\n  - role: builder\n---\nShip small.\n",
    );
    let (code, out, err) = sb.mira(None, &["hooks", "setup"]);
    assert_eq!(code, 0, "{out}{err}");
    sb.launch();
    let first = sb.first_pane();
    sb.call(Request::TeamStart { title: None, skills: None, team: "duo".into(), task: None, pane_id: Some(first), host: None, dir: None, on: None, cwd: None });
    let scout = sb.wait_for("the scout", LONG, || sb.member("scout").and_then(|m| m["pane"].as_str().map(String::from)));
    let builder = sb.wait_for("the builder", LONG, || sb.member("builder").and_then(|m| m["pane"].as_str().map(String::from)));
    sb.nth_start(&scout, 1);
    sb.nth_start(&builder, 1);
    let first_id = sb.wait_for("the scout's conversation", LONG, || sb.events("agy-session", &scout).into_iter().next())
        ["conversation"]
        .as_str()
        .unwrap()
        .to_string();
    let ok = |from: &str, args: &[&str]| {
        let (code, out, err) = sb.mira(Some(from), args);
        assert_eq!(code, 0, "{args:?}: {out}{err}");
    };

    ok(&scout, &["agent", "send", "builder", "check the build"]);
    sb.wait_for("the builder's echo", LONG, || sb.screen(&builder).filter(|s| s.contains("got: [message from scout")));
    ok(&builder, &["agent", "send", "scout", "it is green"]);
    ok(&builder, &["agent", "wait", "scout"]);
    // Its Stop hook reported the turn's end; the fake logs it once that
    // hook's `mira` has exited, a moment after.
    sb.wait_for("the scout's turn done", LONG, || (sb.events("turn-done", &scout).len() == 1).then_some(()));
    let got = &sb.events("message", &scout)[0];
    assert_eq!(got["text"], "[message from builder, via mira agent send]\nit is green");

    ok(&builder, &["agent", "clear", "scout"]);
    let next = sb.wait_for("the scout's new conversation", LONG, || sb.events("agy-session", &scout).into_iter().nth(1))
        ["conversation"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(next, first_id);
    assert_eq!(sb.events("message", &scout)[1]["text"], "/clear");
    sb.wait_for("the new conversation recorded", LONG, || {
        let file = ["Library/Application Support/Mirador", ".local/share/mirador"]
            .iter()
            .find_map(|d| std::fs::read_to_string(sb.home.join(d).join("session.json")).ok())?;
        file.contains(&format!("\"antigravity:{next}\"")).then_some(())
    });
    // Its next message goes into the new conversation's box.
    ok(&builder, &["agent", "send", "scout", "again"]);
    ok(&builder, &["agent", "wait", "scout"]);
    // Read at once: the wait did not end before the turn began.
    assert_eq!(sb.events("message", &scout)[2]["text"], "[message from builder, via mira agent send]\nagain");
    sb.wait_for("the scout's second turn done", LONG, || (sb.events("turn-done", &scout).len() == 2).then_some(()));
}

/// A message for an agent whose input box holds the person's draft waits
/// for it (#244): pasted into it, the two went out as one prompt, the
/// person's half-typed answer read as their whole one. Once the person
/// sends the draft, the message goes in as a prompt of its own. An empty
/// box — its placeholder showing, which reads as text — takes a message at
/// once, and `--force` still types into a draft. Proves the cursor's way
/// through xterm too: the draft is seen by where it is.
#[test]
fn a_message_waits_for_the_persons_draft() {
    e2e!();
    let mut sb = Sandbox::new("senddraft");
    sb.set_env("E2E_TURN_MS", "1500");
    sb.launch();
    let first = sb.first_pane();
    let pane = sb.call(Request::AgentNew {
        role: None,
        harness: None,
        title: None,
        task: None,
        target: None,
        pane_id: Some(first.clone()),
        host: None,
        dir: None,
        on: None,
    })["paneId"]
        .as_str()
        .unwrap()
        .to_string();
    sb.wait_for("its session", LONG, || sb.events("hooked", &pane).into_iter().next());
    sb.wait_for_screen(&pane, "its placeholder", LONG, |s| s.contains("❯ Try \"fake\""));
    let texts = || -> Vec<String> {
        sb.events("message", &pane).iter().map(|m| m["text"].as_str().unwrap_or_default().to_string()).collect()
    };

    // The person has typed `pa`, not sent it.
    sb.type_into(&pane, "pa");
    sb.wait_for_screen(&pane, "the draft", LONG, |s| s.contains("❯ pa"));
    let sent = send(&sb, &first, &pane, "hello queued").unwrap();
    let why = sent["queued"]["why"].as_str().unwrap_or_default();
    assert!(why.starts_with("the person has a draft in its pane"), "{sent}");
    let id = sent["queued"]["id"].as_u64().unwrap();
    // A second waits behind it, whatever the box shows by then.
    let behind = send(&sb, &first, &pane, "hello second").unwrap();
    assert_eq!(behind["queued"]["ahead"], 1, "{behind}");
    let at = sb.call(Request::AgentQueued { message_id: id });
    assert_eq!((at["ahead"].as_u64(), at["deliveredMs"].as_u64()), (Some(0), None), "{at}");
    assert!(texts().is_empty(), "nothing was sent: {:?}", texts());
    // The snapshot the app draws from says how many wait, for its pane to
    // show: `2 messages waiting`.
    let waiting = || {
        let snapshot = sb.snapshot();
        snapshot["agents"].as_array()?.iter().find(|a| a["paneId"] == pane.as_str())?["queued"].as_u64()
    };
    assert_eq!(waiting(), Some(2));

    // The person sends it: theirs alone, then each message on its own.
    sb.type_into(&pane, "\r");
    let got = sb.wait_for("the draft, then both messages", LONG, || Some(texts()).filter(|t| t.len() >= 3));
    assert_eq!(got, ["pa", "hello queued", "hello second"]);
    assert!(sb.call(Request::AgentQueued { message_id: id })["deliveredMs"].as_u64().is_some());
    sb.wait_for("none waiting", LONG, || (waiting() == Some(0)).then_some(()));

    // An empty box, its placeholder up: at once.
    sb.wait_for("the turns to end", LONG, || (sb.events("turn-done", &pane).len() == 3).then_some(()));
    sb.wait_for_screen(&pane, "its placeholder again", LONG, |s| s.lines().last().is_some_and(|l| l.contains("❯ Try")));
    let now = send(&sb, &first, &pane, "hello now").unwrap();
    assert!(now.get("queued").is_none(), "{now}");
    sb.wait_for("the message", LONG, || texts().contains(&"hello now".to_string()).then_some(()));

    // Forced, into a draft: typed now, sent with it, as before.
    sb.wait_for("its turn to end", LONG, || (sb.events("turn-done", &pane).len() == 4).then_some(()));
    sb.type_into(&pane, "pa");
    sb.wait_for_screen(&pane, "the draft", LONG, |s| s.lines().last().is_some_and(|l| l.contains("❯ pa")));
    sb.request(Request::AgentSend { now: false,
        title: None,
        to: pane.clone(),
        message: "forced".into(),
        pane_id: Some(first.clone()),
        force: true,
        card: None,
    })
    .unwrap();
    let merged = sb.wait_for("the forced message", LONG, || texts().into_iter().find(|t| t.contains("forced")));
    assert!(merged.starts_with("pa"), "{merged:?}");

    // What reads as a draft in a pane no one ever typed into is none: a
    // message goes in at once.
    let other = sb.call(Request::AgentNew {
        role: None,
        harness: None,
        title: None,
        task: None,
        target: None,
        pane_id: Some(first.clone()),
        host: None,
        dir: None,
        on: None,
    })["paneId"]
        .as_str()
        .unwrap()
        .to_string();
    sb.wait_for("its session", LONG, || sb.events("hooked", &other).into_iter().next());
    sb.wait_for_screen(&other, "its placeholder", LONG, |s| s.contains("❯ Try \"fake\""));
    send(&sb, &first, &other, "leave a !draft").unwrap();
    sb.wait_for_screen(&other, "text in its box", LONG, |s| s.lines().last().is_some_and(|l| l.contains("❯ leftover")));
    let at_once = send(&sb, &first, &other, "hello anyway").unwrap();
    assert!(at_once.get("queued").is_none(), "{at_once}");
    sb.wait_for("the message", LONG, || {
        sb.events("message", &other).into_iter().find(|m| m["text"] == "hello anyway")
    });
}

/// The person pushes in what Mirador holds: `send-queued` types the
/// messages queued behind their draft now, oldest first, the first into the
/// draft as `--force` would, the next into the turn that one starts, with
/// Claude Code's send-now after it; with nothing queued it is refused.
#[test]
fn queued_messages_go_in_when_the_person_says() {
    e2e!();
    let mut sb = Sandbox::new("sendqueued");
    sb.set_env("E2E_TURN_MS", "4000");
    sb.launch();
    let first = sb.first_pane();
    let pane = sb.call(Request::AgentNew {
        role: None,
        harness: None,
        title: None,
        task: None,
        target: None,
        pane_id: Some(first.clone()),
        host: None,
        dir: None,
        on: None,
    })["paneId"]
        .as_str()
        .unwrap()
        .to_string();
    sb.wait_for("its session", LONG, || sb.events("hooked", &pane).into_iter().next());
    sb.wait_for_screen(&pane, "its placeholder", LONG, |s| s.contains("❯ Try \"fake\""));
    let texts = || -> Vec<String> {
        sb.events("message", &pane).iter().map(|m| m["text"].as_str().unwrap_or_default().to_string()).collect()
    };
    let push = || sb.request(Request::AgentSendQueued { to: pane.clone(), pane_id: Some(first.clone()) });
    let sent_first = |t: &[String]| t.iter().any(|t| t == "pahello queued").then_some(());

    sb.type_into(&pane, "pa");
    sb.wait_for_screen(&pane, "the draft", LONG, |s| s.contains("❯ pa"));
    let held = send(&sb, &first, &pane, "hello queued").unwrap();
    assert!(held["queued"]["why"].as_str().unwrap_or_default().starts_with("the person has a draft"), "{held}");
    let second = send(&sb, &first, &pane, "hello second").unwrap()["queued"]["id"].as_u64().unwrap();
    assert!(texts().is_empty(), "nothing was sent: {:?}", texts());

    let pushed = push().unwrap();
    assert_eq!((pushed["paneId"].as_str(), pushed["pushed"].as_u64()), (Some(pane.as_str()), Some(2)), "{pushed}");
    // Into the draft the person left, at once; the next into the turn that
    // starts, typed before that turn ends.
    sb.wait_for("the first message", LONG, || sent_first(&texts()));
    sb.wait_for("the second typed in", LONG, || {
        sb.call(Request::AgentQueued { message_id: second })["deliveredMs"].as_u64()
    });
    assert!(sb.events("turn-done", &pane).is_empty(), "the second waited for the first's turn to end");
    let got = sb.wait_for("both messages", LONG, || Some(texts()).filter(|t| t.len() >= 2));
    assert_eq!(got, ["pahello queued", "hello second"]);
    // Send-now after the second alone: the first went to an idle agent.
    let keys = || -> Vec<u64> { sb.events("key", &pane).iter().filter_map(|k| k["byte"].as_u64()).collect() };
    sb.wait_for("its send-now chord", LONG, || Some(keys()).filter(|k| k.len() >= 2));
    let order: Vec<String> = sb
        .agent_events()
        .into_iter()
        .filter(|e| e["pane"] == pane.as_str() && (e["event"] == "message" || e["event"] == "key"))
        .map(|e| e["text"].as_str().map_or_else(|| format!("key {}", e["byte"]), str::to_string))
        .collect();
    assert_eq!(order, ["pahello queued", "hello second", "key 24", "key 19"]);
    let waiting = || {
        let snapshot = sb.snapshot();
        snapshot["agents"].as_array()?.iter().find(|a| a["paneId"] == pane.as_str())?["queued"].as_u64()
    };
    sb.wait_for("none waiting", LONG, || (waiting() == Some(0)).then_some(()));

    let none = push().unwrap_err();
    assert!(none.contains("has no messages queued"), "{none}");
}

/// A draft whose cursor was moved back to its start parks the cursor where
/// an empty box does, and with the typing window over only one thing tells
/// them apart: the placeholder is dim, the person's text is not.
#[test]
fn a_draft_with_the_cursor_at_its_start_is_a_draft() {
    e2e!();
    let mut sb = Sandbox::new("draftstart");
    sb.launch();
    let first = sb.first_pane();
    let pane = sb.call(Request::AgentNew {
        role: None,
        harness: None,
        title: None,
        task: None,
        target: None,
        pane_id: Some(first.clone()),
        host: None,
        dir: None,
        on: None,
    })["paneId"]
        .as_str()
        .unwrap()
        .to_string();
    sb.wait_for("its session", LONG, || sb.events("hooked", &pane).into_iter().next());
    sb.wait_for_screen(&pane, "its placeholder", LONG, |s| s.contains("❯ Try \"fake\""));
    let texts = || -> Vec<String> {
        sb.events("message", &pane).iter().map(|m| m["text"].as_str().unwrap_or_default().to_string()).collect()
    };

    // `pa`, then Ctrl+A: the cursor back right after `❯ `.
    sb.type_into(&pane, "pa\x01");
    let at_start = || {
        let read = sb.call(Request::ReadScreen { pane_id: Some(pane.clone()), lines: None });
        let text = read["text"].as_str().unwrap_or_default().to_string();
        let row = text.lines().position(|l| l.starts_with("❯ pa"))?;
        (read["cursor"] == serde_json::json!([row, 2])).then_some(())
    };
    sb.wait_for("the cursor at the draft's start", LONG, at_start);
    // Past the typing window (`TYPING_QUIET`, 2 s), which nothing on
    // screen marks: only the draft can hold the message now.
    std::thread::sleep(Duration::from_millis(2500));
    let sent = send(&sb, &first, &pane, "hello").unwrap();
    let why = sent["queued"]["why"].as_str().unwrap_or_default();
    assert!(why.starts_with("the person has a draft in its pane"), "{sent}");

    // Ctrl+E and Enter: theirs alone, then the message.
    sb.type_into(&pane, "\x05\r");
    let got = sb.wait_for("the draft, then the message", LONG, || Some(texts()).filter(|t| t.len() >= 2));
    assert_eq!(got, ["pa", "hello"]);
}

/// A message for Codex at work on a turn waits for the turn to end
/// (#246): typed into it, Codex took it as a steer and dropped what it was
/// doing. Codex is seen at work by its screen, its status line over its
/// input box. Claude Code at work, by its hooks, takes it at once, as
/// before: it reads it at its next tool call. `--force` still types at
/// once into either.
#[test]
fn a_message_waits_for_codexs_turn_to_end() {
    e2e!();
    let mut sb = Sandbox::new("sendworking");
    sb.set_env("E2E_TURN_MS", "4000");
    sb.launch();
    let first = sb.first_pane();
    for harness in [cmux_protocol::Harness::Codex, cmux_protocol::Harness::Claude] {
        let pane = sb.call(Request::AgentNew {
            role: None,
            harness: Some(harness),
            title: None,
            task: None,
            target: None,
            pane_id: Some(first.clone()),
            host: None,
            dir: None,
            on: None,
        })["paneId"]
            .as_str()
            .unwrap()
            .to_string();
        sb.wait_for_screen(&pane, "its input box", LONG, |s| s.lines().last().is_some_and(|l| l.starts_with('›') || l.starts_with('❯')));
        let texts = || -> Vec<String> {
            sb.events("message", &pane).iter().map(|m| m["text"].as_str().unwrap_or_default().to_string()).collect()
        };
        let at_work = || match harness {
            cmux_protocol::Harness::Codex => sb.screen(&pane).is_some_and(|s| s.contains("esc to interrupt")),
            _ => {
                let agents = sb.call(Request::AgentList)["agents"].as_array().cloned().unwrap_or_default();
                agents.iter().any(|a| a["paneId"] == pane.as_str() && a["status"] == "working")
            }
        };

        // Idle: at once. Then at work on it.
        let now = send(&sb, &first, &pane, "a long job").unwrap();
        assert!(now.get("queued").is_none(), "{harness:?}: {now}");
        sb.wait_for("the agent at work", LONG, || at_work().then_some(()));
        let sent = send(&sb, &first, &pane, "after your job").unwrap();
        if harness == cmux_protocol::Harness::Codex {
            let why = sent["queued"]["why"].as_str().unwrap_or_default();
            assert_eq!(why, "it is at work; it goes in once its turn ends", "{sent}");
            assert!(!texts().iter().any(|t| t.contains("after your job")), "typed into Codex's turn");
            let id = sent["queued"]["id"].as_u64().unwrap();
            let got = sb.wait_for("the job, then the message", LONG, || Some(texts()).filter(|t| t.len() >= 2));
            assert_eq!(got.len(), 2, "{got:?}");
            assert!(got[1].ends_with("after your job"), "{got:?}");
            // Typed once the turn was over, by the queue: delivered once
            // seen to go in, just after the fake has it.
            sb.wait_for("it delivered", LONG, || sb.call(Request::AgentQueued { message_id: id })["deliveredMs"].as_u64());
        } else {
            // Typed at once: the fake reads it once its turn is over.
            assert!(sent.get("queued").is_none(), "Claude Code at work: {sent}");
            sb.wait_for("the message", LONG, || texts().iter().any(|t| t.ends_with("after your job")).then_some(()));
        }

        // Forced, at work: typed now, as before.
        sb.wait_for("the agent at work again", LONG, || at_work().then_some(()));
        let forced = sb
            .request(Request::AgentSend { now: false,
                title: None,
                to: pane.clone(),
                message: "forced in".into(),
                pane_id: Some(first.clone()),
                force: true,
                card: None,
            })
            .unwrap();
        assert!(forced.get("queued").is_none(), "{harness:?}: {forced}");
        sb.wait_for("the forced message", LONG, || texts().iter().any(|t| t.ends_with("forced in")).then_some(()));
    }
}

/// A message typed and left in the input box is never reported sent: an
/// agent that ignores Enter (`!deaf`) gets it, Enter, and Enter once more,
/// and the send fails saying so, the pane's attention ring up. The send
/// that made it deaf went in as any other.
#[test]
fn a_message_left_in_the_input_box_is_not_reported_sent() {
    e2e!();
    let mut sb = Sandbox::new("unsent");
    sb.launch();
    let first = sb.first_pane();
    for harness in [cmux_protocol::Harness::Claude, cmux_protocol::Harness::Codex] {
        let pane = sb.call(Request::AgentNew {
            role: None,
            harness: Some(harness),
            title: None,
            task: None,
            target: None,
            pane_id: Some(first.clone()),
            host: None,
            dir: None,
            on: None,
        })["paneId"]
            .as_str()
            .unwrap()
            .to_string();
        sb.wait_for_screen(&pane, "its input box", LONG, |s| s.lines().last().is_some_and(|l| l.starts_with('›') || l.starts_with('❯')));
        let texts = || -> Vec<String> {
            sb.events("message", &pane).iter().map(|m| m["text"].as_str().unwrap_or_default().to_string()).collect()
        };
        let (code, _, err) = sb.mira(Some(&first), &["agent", "send", &pane, "!deaf"]);
        assert_eq!(code, 0, "{harness:?}: {err}");
        sb.wait_for("the agent deaf", LONG, || texts().iter().any(|t| t == "!deaf").then_some(()));
        // Focus away from it, so its ring is not read at once.
        sb.call(Request::FocusPane { pane_id: first.clone() });

        let (code, _, err) = sb.mira(Some(&first), &["agent", "send", &pane, "are you there"]);
        assert_ne!(code, 0, "{harness:?}: reported sent");
        assert!(err.contains("typed but not submitted: the message is still in its input box"), "{harness:?}: {err}");
        assert!(sb.screen(&pane).is_some_and(|s| s.contains("are you there")), "{harness:?}: in its box");
        assert!(!texts().iter().any(|t| t.contains("are you there")), "{harness:?}: it took it in");
        sb.wait_for("its attention ring", LONG, || {
            sb.snapshot()["unreadPanes"].as_array().is_some_and(|p| p.iter().any(|p| p == pane.as_str())).then_some(())
        });
    }
}

/// A message left stuck in the input box holds the next ones back, as a
/// person's draft does: never pasted into it with the stuck one (#244).
/// Three queued behind a turn of Codex's: the first makes it deaf, the
/// second sticks, and the third stays queued, counted, out of the box.
#[test]
fn a_message_stuck_in_the_box_holds_the_queue() {
    e2e!();
    let mut sb = Sandbox::new("stuckqueue");
    sb.set_env("E2E_TURN_MS", "4000");
    sb.launch();
    let first = sb.first_pane();
    let pane = sb.call(Request::AgentNew {
        role: None,
        harness: Some(cmux_protocol::Harness::Codex),
        title: None,
        task: None,
        target: None,
        pane_id: Some(first.clone()),
        host: None,
        dir: None,
        on: None,
    })["paneId"]
        .as_str()
        .unwrap()
        .to_string();
    sb.wait_for_screen(&pane, "its input box", LONG, |s| s.lines().last().is_some_and(|l| l.starts_with('›')));
    send(&sb, &first, &pane, "a long job").unwrap();
    sb.wait_for_screen(&pane, "it at work", LONG, |s| s.contains("esc to interrupt"));
    let queued = |text: &str| send(&sb, &first, &pane, text).unwrap()["queued"]["id"].as_u64().expect(text);
    let (deaf, stuck, held) = (queued("!deaf"), queued("stuck one"), queued("held one"));

    let state = |id: u64| sb.call(Request::AgentQueued { message_id: id });
    sb.wait_for("the deaf one in", LONG, || state(deaf)["deliveredMs"].as_u64());
    sb.wait_for("the stuck one failed", LONG, || state(stuck)["failed"].as_str().map(String::from));
    // Long enough for the deliverer to look several times (every 500 ms).
    std::thread::sleep(Duration::from_secs(3));
    let screen = sb.screen(&pane).unwrap_or_default();
    assert!(screen.contains("stuck one") && !screen.contains("held one"), "pasted into the stuck box:\n{screen}");
    let now = state(held);
    assert_eq!((now["ahead"].as_u64(), now["deliveredMs"].as_u64()), (Some(0), None), "{now}");
    let agents = sb.call(Request::AgentList)["agents"].as_array().cloned().unwrap_or_default();
    let counted = agents.iter().find(|a| a["paneId"] == pane.as_str()).map(|a| a["queued"].clone());
    assert_eq!(counted, Some(serde_json::json!(1)), "{agents:?}");
}

/// `send --now` goes into a turn at work: a working Claude Code is pressed
/// its send-now chord after the message, Ctrl+X Ctrl+S, and a plain send
/// presses nothing; a working Codex is typed into at once, as a steer,
/// rather than queued. A harness with no send-now is refused, and nothing
/// is typed.
#[test]
fn a_message_sent_now_goes_into_the_turn() {
    e2e!();
    let mut sb = Sandbox::new("sendnow");
    sb.set_env("E2E_TURN_MS", "4000");
    sb.launch();
    let first = sb.first_pane();
    let open = |harness| {
        let pane = sb.call(Request::AgentNew {
            role: None,
            harness: Some(harness),
            title: None,
            task: None,
            // A tab each: three splits of one would leave Codex too narrow
            // for its status line to read whole.
            target: Some("tab".into()),
            pane_id: Some(first.clone()),
            host: None,
            dir: None,
            on: None,
        })["paneId"]
            .as_str()
            .unwrap()
            .to_string();
        sb.nth_start(&pane, 1);
        pane
    };
    let texts = |pane: &str| -> Vec<String> {
        sb.events("message", pane).iter().map(|m| m["text"].as_str().unwrap_or_default().to_string()).collect()
    };
    let sent = |pane: &str, text: &str| texts(pane).iter().any(|t| t.ends_with(text)).then_some(());

    // Claude Code, at work by its hooks.
    let claude = open(cmux_protocol::Harness::Claude);
    sb.wait_for_screen(&claude, "its input box", LONG, |s| s.lines().last().is_some_and(|l| l.starts_with('❯')));
    let working = || {
        let agents = sb.call(Request::AgentList)["agents"].as_array().cloned().unwrap_or_default();
        agents.iter().any(|a| a["paneId"] == claude.as_str() && a["status"] == "working").then_some(())
    };
    let keys = || -> Vec<u64> { sb.events("key", &claude).iter().filter_map(|k| k["byte"].as_u64()).collect() };
    send(&sb, &first, &claude, "a long job").unwrap();
    sb.wait_for("Claude Code at work", LONG, working);
    send(&sb, &first, &claude, "after your job").unwrap();
    sb.wait_for("the plain message", LONG, || sent(&claude, "after your job"));
    // Its own turn begun, then a message sent now.
    sb.wait_for("Claude Code at work on it", LONG, working);
    let (code, out, err) = sb.mira(Some(&first), &["agent", "send", &claude, "--now", "push it in"]);
    assert_eq!(code, 0, "send --now: {out}{err}");
    assert!(!out.contains("queued"), "{out}");
    sb.wait_for("the message sent now", LONG, || sent(&claude, "push it in"));
    let pressed = sb.wait_for("its send-now chord", LONG, || Some(keys()).filter(|k| k.len() >= 2));
    assert_eq!(pressed, [0x18, 0x13], "Ctrl+X Ctrl+S, once");
    // Logged after the message, as typed: the plain send pressed nothing.
    let order: Vec<String> = sb
        .agent_events()
        .into_iter()
        .filter(|e| e["pane"] == claude.as_str() && (e["event"] == "message" || e["event"] == "key"))
        .map(|e| e["text"].as_str().map_or_else(|| format!("key {}", e["byte"]), |t| t.rsplit('\n').next().unwrap().to_string()))
        .collect();
    assert_eq!(order, ["a long job", "after your job", "push it in", "key 24", "key 19"]);

    // Codex at work: typed now, not queued.
    let codex = open(cmux_protocol::Harness::Codex);
    sb.wait_for_screen(&codex, "its input box", LONG, |s| s.lines().last().is_some_and(|l| l.starts_with('›')));
    send(&sb, &first, &codex, "a long job").unwrap();
    sb.wait_for("Codex at work", LONG, || sb.screen(&codex).filter(|s| s.contains("esc to interrupt")));
    let steer = sb
        .request(Request::AgentSend {
            now: true,
            title: None,
            to: codex.clone(),
            message: "steer it".into(),
            pane_id: Some(first.clone()),
            force: false,
            card: None,
        })
        .unwrap();
    assert!(steer.get("queued").is_none(), "Codex at work, sent now: {steer}");
    sb.wait_for("the steer", LONG, || sent(&codex, "steer it"));
    assert!(sb.events("key", &codex).is_empty(), "nothing pressed after Codex's steer");

    // Pi has no send-now: refused, and nothing typed.
    let pi = open(cmux_protocol::Harness::Pi);
    let (code, _, err) = sb.mira(Some(&first), &["agent", "send", &pi, "--now", "hi"]);
    assert_ne!(code, 0);
    assert!(err.contains("runs Pi, which has no send-now: send without --now"), "{err}");
    let (code, out, err) = sb.mira(Some(&first), &["agent", "send", &pi, "hi again"]);
    assert_eq!(code, 0, "{out}{err}");
    sb.wait_for("the plain message", LONG, || sent(&pi, "hi again"));
    assert_eq!(texts(&pi), ["hi again"], "the refused one was never typed");
}

/// `send --wait` on a queued message waits for it to go in, then for the
/// turn it starts — not for the turn the person's own prompt starts
/// first — and a wait that runs out first says it is still queued.
#[test]
fn a_queued_messages_wait_is_for_its_own_turn() {
    e2e!();
    const TURN_MS: u64 = 1500;
    let mut sb = Sandbox::new("senddraftwait");
    sb.set_env("E2E_TURN_MS", &TURN_MS.to_string());
    sb.launch();
    let first = sb.first_pane();
    let pane = sb.call(Request::AgentNew {
        role: None,
        harness: None,
        title: None,
        task: None,
        target: None,
        pane_id: Some(first.clone()),
        host: None,
        dir: None,
        on: None,
    })["paneId"]
        .as_str()
        .unwrap()
        .to_string();
    sb.wait_for("its session", LONG, || sb.events("hooked", &pane).into_iter().next());
    sb.wait_for_screen(&pane, "its placeholder", LONG, |s| s.contains("❯ Try \"fake\""));
    sb.type_into(&pane, "pa");
    sb.wait_for_screen(&pane, "the draft", LONG, |s| s.contains("❯ pa"));

    let early = send(&sb, &first, &pane, "early").unwrap()["queued"]["id"].as_u64().expect("queued");
    let (code, out, err) = sb.mira(Some(&first), &["agent", "send", &pane, "--wait", "--timeout", "2", "middle"]);
    assert_eq!(code, 124, "{out}{err}");
    assert!(out.contains(&format!("queued for {pane}: the person has a draft in its pane")), "{out}");
    assert!(err.contains("still queued after 2s, not delivered"), "{err}");

    let waiter = {
        let mira = sb.mira_command(Some(&first), &["agent", "send", &pane, "--wait", "--timeout", "40", "later"]);
        std::thread::spawn(move || {
            let mut mira = mira;
            mira.output().map(|o| (o.status.code(), String::from_utf8_lossy(&o.stderr).into_owned()))
        })
    };
    // Ids go up one a message: `later` is two after `early`.
    sb.wait_for("the send to be queued", LONG, || {
        (sb.call(Request::AgentQueued { message_id: early + 2 })["ahead"] == 2).then_some(())
    });
    let entered = std::time::Instant::now();
    sb.type_into(&pane, "\r");
    let (code, err) = waiter.join().unwrap().unwrap();
    assert_eq!(code, Some(0), "{err}");
    // Each of the four turns sleeps E2E_TURN_MS before its stop hook, so a
    // wait that ends on the last one cannot end sooner; one ending on
    // `middle`'s stop, where `later` goes in, ends a turn short.
    assert!(
        entered.elapsed() >= 4 * Duration::from_millis(TURN_MS),
        "the wait ended before the last turn could"
    );
    // Every turn — the draft's, then each message's — done when the wait
    // ends: neither the draft's nor an earlier message's ended it.
    let texts: Vec<String> = sb.events("message", &pane).iter().map(|m| m["text"].as_str().unwrap_or_default().to_string()).collect();
    assert_eq!(texts, ["pa", "early", "middle", "later"]);
    // Waited for, not counted at once: the fake logs `turn-done` after its
    // stop hook, and that hook is what ends the wait.
    sb.wait_for("the wait ended on the last message's turn", LONG, || {
        (sb.events("turn-done", &pane).len() == 4).then_some(())
    });
}
