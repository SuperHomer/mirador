//! Teams, end to end: started in a tab of their own, kept track of, and
//! brought back (#119). Skipped unless `MIRA_E2E=1`.

use std::time::Duration;

use cmux_e2e::{e2e, Sandbox};
use cmux_protocol::Request;

const LONG: Duration = Duration::from_secs(45);

fn state(sb: &Sandbox, name: &str) -> Option<String> {
    sb.member(name).and_then(|m| m["state"].as_str().map(String::from))
}

fn pane_of(sb: &Sandbox, name: &str) -> String {
    sb.member(name).and_then(|m| m["pane"].as_str().map(String::from)).expect(name)
}

#[test]
fn a_team_starts_is_tracked_and_comes_back() {
    e2e!();
    let mut sb = Sandbox::new("teams");
    sb.write(".mirador/roles/planner.md", "---\nmodel: opus\n---\nYou plan.\n");
    sb.write(".mirador/roles/reviewer.md", "---\nmodel: haiku\n---\nYou review.\n");
    sb.write(
        ".mirador/teams/squad.md",
        "---\nmembers:\n  - role: planner\n    lead: true\n  - role: reviewer\n    count: 2\n---\nShip small.\n",
    );
    sb.launch();
    let first = sb.first_pane();

    let tab = sb.call(Request::TeamStart { title: None,
        team: "squad".into(),
        task: Some("plan the chart".into()),
        pane_id: Some(first.clone()),
        host: None,
        dir: None,
        on: None,
        cwd: None,
    })["tabId"]
        .as_str()
        .unwrap()
        .to_string();

    // One tab, three members, each its own agent; the task to the lead only.
    let names: Vec<String> = sb.wait_for("the team to list", LONG, || {
        let t = sb.teams().into_iter().find(|t| t["tabId"] == tab.as_str())?;
        Some(t["members"].as_array()?.iter().map(|m| m["name"].as_str().unwrap().to_string()).collect())
    });
    assert_eq!(names, ["planner", "reviewer-1", "reviewer-2"]);
    let planner = sb.nth_start(&pane_of(&sb, "planner"), 1);
    assert_eq!(planner.last().map(String::as_str), Some("plan the chart"), "{planner:?}");
    let r2 = sb.nth_start(&pane_of(&sb, "reviewer-2"), 1);
    assert_eq!(cmux_e2e::flag(&r2, "--name").as_deref(), Some("reviewer-2"));
    assert_ne!(r2.last().map(String::as_str), Some("plan the chart"), "only the lead gets the task");
    let prompt = std::fs::read_to_string(cmux_e2e::flag(&r2, "--append-system-prompt-file").unwrap()).unwrap();
    assert!(prompt.starts_with("You review.\n\n# Your team: squad"), "{prompt}");
    assert!(prompt.contains("- `reviewer-1` (reviewer)") && prompt.contains("Ship small."), "{prompt}");
    for name in ["planner", "reviewer-1", "reviewer-2"] {
        sb.wait_for(&format!("{name} running"), LONG, || state(&sb, name).filter(|s| s == "running"));
    }

    // One exits to its shell, another's pane is closed.
    let r1 = pane_of(&sb, "reviewer-1");
    sb.type_into(&r1, "/exit\r");
    sb.wait_for("reviewer-1 exited", LONG, || state(&sb, "reviewer-1").filter(|s| s == "exited"));
    sb.call(Request::ClosePane { pane_id: pane_of(&sb, "reviewer-2") });
    sb.wait_for("reviewer-2 closed", LONG, || state(&sb, "reviewer-2").filter(|s| s == "closed"));

    // A restart never types into a shell that is running something.
    sb.type_into(&r1, "sleep 307\r");
    sb.wait_for("the sleep to run", LONG, || cmux_e2e::process_running("^sleep 307$").then_some(()));
    let outcome = |done: &serde_json::Value, name: &str| {
        done["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == name)
            .and_then(|m| m["outcome"].as_str().map(String::from))
    };
    let done = sb.call(Request::TeamRestart { members: vec![], pane_id: Some(pane_of(&sb, "planner")) });
    assert_eq!(outcome(&done, "planner").as_deref(), Some("running"));
    assert_eq!(outcome(&done, "reviewer-1").as_deref(), Some("busy"));
    assert_eq!(outcome(&done, "reviewer-2").as_deref(), Some("reopened"));
    assert_eq!(sb.events("start", &r1).len(), 1, "nothing was typed into the busy shell");
    sb.nth_start(&pane_of(&sb, "reviewer-2"), 1);

    // Idle again, it is restarted in its own pane.
    sb.type_into(&r1, "\x03");
    sb.wait_for("the sleep to end", LONG, || (!cmux_e2e::process_running("^sleep 307$")).then_some(()));
    let done = sb.call(Request::TeamRestart { members: vec!["reviewer-1".into()], pane_id: Some(r1.clone()) });
    assert_eq!(outcome(&done, "reviewer-1").as_deref(), Some("restarted"));
    let again = sb.nth_start(&r1, 2);
    assert_eq!(cmux_e2e::flag(&again, "--name").as_deref(), Some("reviewer-1"));

    // A new member is numbered after its role's, its task its first
    // message and a card on the tab's board, for it.
    sb.call(Request::TeamAdd {
        role: "reviewer".into(),
        name: None,
        task: Some("look at the auth change".into()),
        pane_id: Some(r1.clone()),
        title: None,
    });
    let r3 = sb.wait_for("reviewer-3", LONG, || sb.member("reviewer-3"));
    let r3_pane = r3["pane"].as_str().unwrap();
    let added = sb.nth_start(r3_pane, 1);
    assert_eq!(added.last().map(String::as_str), Some("look at the auth change"), "{added:?}");
    let cards = sb.call(Request::TaskList { all: false, pane_id: Some(r1.clone()) });
    let card = cards["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["title"] == "look at the auth change")
        .cloned()
        .unwrap_or_else(|| sb.fail(&format!("no card for the new member's task: {cards}")));
    assert_eq!(card["pane"], r3_pane, "{card}");
    assert_eq!(card["assignee"], "reviewer-3", "{card}");

    // Quit and relaunch: still the team, in the same tab, every member.
    let before: Vec<(String, String)> = sb.teams()[0]["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["name"].as_str().unwrap().into(), m["pane"].as_str().unwrap().into()))
        .collect();
    sb.quit();
    sb.launch();
    let teams = sb.teams();
    assert_eq!(teams.len(), 1);
    assert_eq!(teams[0]["tabId"], tab.as_str());
    assert!(teams[0]["remoteHost"].is_null(), "a team here runs on no remote: {}", teams[0]);
    let after: Vec<(String, String)> = teams[0]["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["name"].as_str().unwrap().into(), m["pane"].as_str().unwrap().into()))
        .collect();
    assert_eq!(after, before);
}

/// A role opened in a team's tab joins the running team, told its
/// teammates, as `team add` would add it: `mira agent new --role`, and the
/// app's `+ New`, which makes the same call. A plain agent there does not.
#[test]
fn a_role_opened_in_a_teams_tab_joins_the_team() {
    e2e!();
    let mut sb = Sandbox::new("team-join");
    sb.write(".mirador/roles/planner.md", "---\nmodel: opus\n---\nYou plan.\n");
    sb.write(".mirador/roles/reviewer.md", "---\nmodel: haiku\n---\nYou review.\n");
    sb.write(
        ".mirador/teams/squad.md",
        "---\nmembers:\n  - role: planner\n    lead: true\n  - role: reviewer\n---\nShip small.\n",
    );
    sb.launch();
    let first = sb.first_pane();
    let tab = sb.call(Request::TeamStart { title: None, team: "squad".into(), task: None, pane_id: Some(first), host: None, dir: None, on: None, cwd: None })["tabId"]
        .as_str()
        .unwrap()
        .to_string();
    let names = |sb: &Sandbox| -> Vec<String> {
        let t = sb.teams().into_iter().find(|t| t["tabId"] == tab.as_str()).unwrap_or_default();
        t["members"].as_array().into_iter().flatten().map(|m| m["name"].as_str().unwrap().to_string()).collect()
    };
    sb.wait_for("the team to list", LONG, || (names(&sb) == ["planner", "reviewer"]).then_some(()));
    let planner = pane_of(&sb, "planner");

    let agent_new = |role: Option<&str>, task: &str| Request::AgentNew {
        role: role.map(String::from),
        harness: None,
        title: None,
        task: Some(task.into()),
        target: Some("split".into()),
        pane_id: Some(planner.clone()),
        host: None,
        dir: None,
        on: None,
    };
    let joined = sb.call(agent_new(Some("reviewer"), "review the login form"))["paneId"].as_str().unwrap().to_string();
    let member = sb.wait_for("reviewer-2", LONG, || sb.member("reviewer-2"));
    assert_eq!(member["pane"], joined.as_str());
    let start = sb.nth_start(&joined, 1);
    assert_eq!(start.last().map(String::as_str), Some("review the login form"), "{start:?}");
    assert_eq!(cmux_e2e::flag(&start, "--name").as_deref(), Some("reviewer-2"));
    let prompt = std::fs::read_to_string(cmux_e2e::flag(&start, "--append-system-prompt-file").unwrap()).unwrap();
    assert!(prompt.starts_with("You review.\n\n# Your team: squad"), "{prompt}");
    assert!(
        prompt.contains("- `planner` (planner, leads the team)") && prompt.contains("- `reviewer` (reviewer)"),
        "{prompt}"
    );

    // A plain agent opens beside the planner all the same, but is no member.
    let plain = sb.call(agent_new(None, "tidy the README"))["paneId"].as_str().unwrap().to_string();
    let start = sb.nth_start(&plain, 1);
    assert_eq!(start.last().map(String::as_str), Some("tidy the README"), "{start:?}");
    assert_eq!(names(&sb), ["planner", "reviewer", "reviewer-2"]);

    // Nor is a role asked for in a tab of its own: that tab is not the team's.
    let apart = Request::AgentNew {
        role: Some("reviewer".into()),
        harness: None,
        title: None,
        task: Some("review it apart".into()),
        target: Some("tab".into()),
        pane_id: Some(planner.clone()),
        host: None,
        dir: None,
        on: None,
    };
    let apart = sb.call(apart)["paneId"].as_str().unwrap().to_string();
    sb.nth_start(&apart, 1);
    assert_eq!(names(&sb), ["planner", "reviewer", "reviewer-2"]);
}

/// The team that ships with Mirador starts in a sandbox with no role, way
/// or team file at all: a planner and a worker on Claude Code's Opus 5.5,
/// the planner unable to edit, and a reviewer on Codex — each told the
/// omakase way of working.
#[test]
fn the_built_in_omakase_team_starts_out_of_the_box() {
    e2e!();
    let mut sb = Sandbox::new("omakase");
    sb.launch();
    let first = sb.first_pane();
    sb.call(Request::TeamStart { title: None,
        team: "omakase".into(),
        task: Some("add a health check".into()),
        pane_id: Some(first),
        host: None,
        dir: None,
        on: None,
        cwd: None,
    });
    let names: Vec<String> = sb.wait_for("the team", LONG, || {
        let t = sb.teams().into_iter().next()?;
        Some(t["members"].as_array()?.iter().map(|m| m["name"].as_str().unwrap().to_string()).collect())
    });
    assert_eq!(names, ["planner", "worker", "reviewer"]);

    let planner = sb.nth_start(&pane_of(&sb, "planner"), 1);
    assert_eq!(cmux_e2e::flag(&planner, "--model").as_deref(), Some("claude-opus-5-5"));
    assert_eq!(planner.last().map(String::as_str), Some("add a health check"));
    let settings: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(cmux_e2e::flag(&planner, "--settings").expect("the planner's limits")).unwrap(),
    )
    .unwrap();
    assert_eq!(settings["permissions"]["deny"], serde_json::json!(["Edit", "Write", "NotebookEdit"]));
    let prompt = std::fs::read_to_string(cmux_e2e::flag(&planner, "--append-system-prompt-file").unwrap()).unwrap();
    assert!(prompt.contains("You are the planner") && prompt.contains("# The omakase way"), "{prompt}");

    let worker = sb.nth_start(&pane_of(&sb, "worker"), 1);
    assert_eq!(cmux_e2e::flag(&worker, "--model").as_deref(), Some("claude-opus-5-5"));
    // The worker is not limited: its settings only allow the `mira` a
    // team talks with (#322).
    let settings: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(cmux_e2e::flag(&worker, "--settings").expect("the worker's settings")).unwrap(),
    )
    .unwrap();
    assert!(settings["permissions"]["deny"].is_null(), "the worker is not limited: {settings}");
    assert!(settings["permissions"]["allow"].as_array().is_some_and(|a| a.contains(&"Bash(mira agent send *)".into())), "{settings}");

    // The reviewer is Codex: its prompt is its developer_instructions.
    let reviewer_pane = pane_of(&sb, "reviewer");
    let start = sb.wait_for("the reviewer", LONG, || sb.events("start", &reviewer_pane).into_iter().next());
    assert_eq!(start["kind"], "codex");
    let args: Vec<String> = serde_json::from_value(start["args"].clone()).unwrap();
    assert_eq!(cmux_e2e::flag(&args, "--model").as_deref(), Some("gpt-6-luna"));
    let config: toml::Table = toml::from_str(&cmux_e2e::flag(&args, "-c").unwrap()).unwrap();
    let instructions = config["developer_instructions"].as_str().unwrap();
    assert!(instructions.contains("You are the reviewer") && instructions.contains("APPROVE"), "{instructions}");
    assert!(instructions.contains("`planner` (omakase-planner, leads the team)"), "{instructions}");

    // Every member goes by its member name — the Codex one too, which has
    // no session name and once showed as its role, `omakase-reviewer`.
    let agents = sb.call(Request::AgentList)["agents"].as_array().cloned().unwrap();
    let member_of = |pane: &str| {
        agents
            .iter()
            .find(|a| a["paneId"] == pane)
            .and_then(|a| a["member"].as_str().map(String::from))
    };
    assert_eq!(member_of(&reviewer_pane).as_deref(), Some("reviewer"));
    assert_eq!(member_of(&pane_of(&sb, "worker")).as_deref(), Some("worker"));
    let (_, listed, _) = sb.mira(None, &["agent", "list"]);
    let reviewer_line = listed.lines().find(|l| l.starts_with(&reviewer_pane)).unwrap_or_default().to_string();
    assert!(reviewer_line.contains(" reviewer ") && !reviewer_line.contains("omakase-reviewer"), "{listed}");
}

/// `team start --cwd` starts the team a folder sees, not the one the
/// pane's directory does, and every member works in that folder; a
/// relative one is from where `mira` ran. A folder not there opens nothing.
#[test]
fn a_team_starts_in_the_folder_given() {
    e2e!();
    let mut sb = Sandbox::new("teamcwd");
    let other = sb.home.join("other");
    let write = |path: &str, text: &str| {
        let path = other.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(".mirador/roles/scout.md", "---\nmodel: haiku\n---\nYou look around.\n");
    write(".mirador/teams/elsewhere.md", "---\nmembers:\n  - role: scout\n    count: 2\n---\nLook.\n");
    sb.launch();
    let first = sb.first_pane();

    // The pane's directory, the project, does not see the team.
    let (code, _, err) = sb.mira(Some(&first), &["team", "start", "elsewhere"]);
    assert!(code != 0 && err.contains("no team `elsewhere`"), "{err}");

    let out = sb
        .mira_command(Some(&first), &["--json", "team", "start", "elsewhere", "--cwd", "../other", "go"])
        .current_dir(&sb.project)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let real = other.canonicalize().unwrap();
    for name in ["scout-1", "scout-2"] {
        let pane = sb.wait_for(name, LONG, || sb.member(name))["pane"].as_str().unwrap().to_string();
        let start = sb.wait_for(&format!("{name}'s start"), LONG, || sb.events("start", &pane).into_iter().next());
        assert_eq!(start["cwd"], real.to_str().unwrap(), "{start}");
    }
    let tabs = sb.snapshot()["tabs"].as_array().unwrap().len();

    let missing = other.join("gone");
    let err = sb
        .request(Request::TeamStart {
            title: None,
            team: "elsewhere".into(),
            task: None,
            pane_id: Some(first),
            host: None,
            dir: None,
            on: None,
            cwd: Some(missing.to_str().unwrap().into()),
        })
        .expect_err("no such folder");
    assert!(err.contains("no such folder"), "{err}");
    assert_eq!(sb.snapshot()["tabs"].as_array().unwrap().len(), tabs, "a team that cannot start opens nothing");
}

/// A Codex member's prompt reaches it whole however long it is. Typed
/// inline, its launch line was as long as its prompt, and over 1 KB a line
/// typed into a shell is not safe: one still starting, its tty cooked,
/// keeps 1024 bytes of it — here, behind a slow `.zshrc` — and one resized
/// while its line editor works through it garbles it.
#[test]
fn a_codex_member_gets_its_whole_long_prompt() {
    e2e!();
    let mut sb = Sandbox::new("longprompt");
    std::fs::write(sb.home.join(".zshrc"), "echo starting; sleep 1\n").unwrap();
    let prompt = "Review every step against the plan, then say APPROVE or CHANGES. ".repeat(80);
    sb.write(".mirador/roles/coder.md", &format!("---\nharness: codex\nmodel: gpt-6-luna\n---\n{prompt}\n"));
    sb.write(".mirador/teams/pair.md", "---\nmembers:\n  - role: coder\n    lead: true\n---\nShip small.\n");
    sb.launch();
    let first = sb.first_pane();
    sb.call(Request::TeamStart { title: None, team: "pair".into(), task: None, pane_id: Some(first), host: None, dir: None, on: None, cwd: None });
    let pane = sb.wait_for("the coder", LONG, || sb.member("coder"))["pane"].as_str().unwrap().to_string();
    let instructions = |args: &[String]| {
        let config: toml::Table = toml::from_str(&cmux_e2e::flag(args, "-c").expect("a -c")).unwrap();
        config["developer_instructions"].as_str().unwrap().to_string()
    };
    let started = instructions(&sb.nth_start(&pane, 1));
    assert!(started.starts_with(prompt.trim()) && started.ends_with("Ship small."), "{started}");
    assert!(started.len() > 5000);

    // Started again after it exits, from the same file.
    sb.wait_for("the coder running", LONG, || state(&sb, "coder").filter(|s| s == "running"));
    sb.type_into(&pane, "/exit\r");
    sb.wait_for("the coder exited", LONG, || state(&sb, "coder").filter(|s| s == "exited"));
    sb.call(Request::TeamRestart { members: vec!["coder".into()], pane_id: Some(pane.clone()) });
    assert_eq!(instructions(&sb.nth_start(&pane, 2)), started);
}

/// Clearing types each agent's own new-conversation command into it, as a
/// person typing /clear does: Claude Code's `/clear`, Codex's `/new`. A
/// team is cleared teammates first and the lead last, and one waiting on
/// a person is left alone.
#[test]
fn a_team_is_cleared_with_its_lead_last() {
    e2e!();
    let mut sb = Sandbox::new("clear");
    sb.write(".mirador/roles/planner.md", "---\nmodel: opus\n---\nYou plan.\n");
    sb.write(".mirador/roles/reviewer.md", "---\nmodel: haiku\n---\nYou review.\n");
    sb.write(".mirador/roles/coder.md", "---\nharness: codex\n---\nYou code.\n");
    sb.write(
        ".mirador/teams/squad.md",
        "---\nmembers:\n  - role: planner\n    lead: true\n  - role: reviewer\n    count: 2\n  - role: coder\n---\nShip small.\n",
    );
    sb.launch();
    let first = sb.first_pane();
    sb.call(Request::TeamStart { title: None, team: "squad".into(), task: None, pane_id: Some(first), host: None, dir: None, on: None, cwd: None });
    sb.wait_for("the team", LONG, || sb.member("coder"));
    let [planner, r1, r2, coder] = ["planner", "reviewer-1", "reviewer-2", "coder"].map(|n| pane_of(&sb, n));
    for pane in [&planner, &r1, &r2] {
        sb.wait_for("each Claude member's session", LONG, || sb.events("hooked", pane).into_iter().next());
    }
    sb.nth_start(&coder, 1);
    for name in ["planner", "reviewer-1", "reviewer-2", "coder"] {
        sb.wait_for(&format!("{name} running"), LONG, || state(&sb, name).filter(|s| s == "running"));
    }
    let cleared = |pane: &str| {
        sb.events("message", pane).iter().filter(|m| matches!(m["text"].as_str(), Some("/clear" | "/new"))).count()
    };

    // One, by name, from a teammate.
    let (code, _, err) = sb.mira(Some(&planner), &["agent", "clear", "reviewer-1"]);
    assert_eq!(code, 0, "agent clear: {err}");
    sb.wait_for("reviewer-1's /clear", LONG, || (cleared(&r1) == 1).then_some(()));
    // The fake takes it as a turn; a line typed during one waits for it,
    // which would put reviewer-1 after the lead below.
    sb.wait_for("that turn to end", LONG, || sb.events("turn-done", &r1).into_iter().next());

    // The whole team, from the lead: reviewer-2 is waiting on a person.
    sb.call(Request::AgentSend { now: false,
        title: None,
        to: "reviewer-2".into(),
        message: "!ask".into(),
        pane_id: Some(planner.clone()),
        force: false,
        card: None,
    });
    sb.wait_for("reviewer-2 to need you", LONG, || {
        sb.member("reviewer-2").filter(|m| m["status"] == "needsYou")
    });
    let (code, out, err) = sb.mira(Some(&planner), &["--json", "team", "clear"]);
    assert_eq!(code, 0, "team clear: {err}");
    let done: serde_json::Value = serde_json::from_str(&out).unwrap();
    let outcomes: Vec<(String, String)> = done["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["name"].as_str().unwrap().into(), m["outcome"].as_str().unwrap().into()))
        .collect();
    let want = [("reviewer-1", "cleared"), ("reviewer-2", "needs you"), ("coder", "cleared"), ("planner", "cleared")];
    assert_eq!(outcomes, want.map(|(n, o)| (n.to_string(), o.to_string())), "teammates first, the lead last");
    for m in done["members"].as_array().unwrap() {
        match m["name"].as_str().unwrap() {
            "reviewer-2" => assert!(
                m["why"].as_str().is_some_and(|w| w.contains("waiting on a person")),
                "says why reviewer-2 was not cleared: {m}"
            ),
            _ => assert!(m.get("why").is_none(), "a cleared member has no why: {m}"),
        }
    }
    sb.wait_for("every /clear and /new", LONG, || {
        (cleared(&r1) == 2 && cleared(&coder) == 1 && cleared(&planner) == 1).then_some(())
    });
    assert_eq!(cleared(&r2), 0, "nothing typed into a permission prompt");
    let coder_line = sb.events("message", &coder).last().and_then(|m| m["text"].as_str().map(String::from));
    assert_eq!(coder_line.as_deref(), Some("/new"), "Codex starts over with /new");
    let order: Vec<String> = sb
        .agent_events()
        .into_iter()
        .filter(|e| e["event"] == "message" && matches!(e["text"].as_str(), Some("/clear" | "/new")))
        .map(|e| e["pane"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(order.last(), Some(&planner), "the lead is cleared last: {order:?}");
}

/// Keys typed in the caller's own pane are the person typing the clear
/// (`! mira team clear` in the lead's pane), so they do not refuse it, for
/// `team clear` and for `agent clear` alike. A teammate's pane typed into
/// lately still refuses.
#[test]
fn keys_in_the_callers_own_pane_do_not_stop_its_clear() {
    e2e!();
    let mut sb = Sandbox::new("clear-own");
    sb.write(".mirador/roles/planner.md", "---\nmodel: opus\n---\nYou plan.\n");
    sb.write(".mirador/roles/reviewer.md", "---\nmodel: haiku\n---\nYou review.\n");
    sb.write(
        ".mirador/teams/pair.md",
        "---\nmembers:\n  - role: planner\n    lead: true\n  - role: reviewer\n---\nShip small.\n",
    );
    sb.launch();
    let first = sb.first_pane();
    sb.call(Request::TeamStart { title: None, team: "pair".into(), task: None, pane_id: Some(first), host: None, dir: None, on: None, cwd: None });
    sb.wait_for("the team", LONG, || sb.member("reviewer"));
    let [planner, reviewer] = ["planner", "reviewer"].map(|n| pane_of(&sb, n));
    for pane in [&planner, &reviewer] {
        sb.wait_for("each member's session", LONG, || sb.events("hooked", pane).into_iter().next());
    }
    for name in ["planner", "reviewer"] {
        sb.wait_for(&format!("{name} running"), LONG, || state(&sb, name).filter(|s| s == "running"));
    }
    let cleared = |pane: &str| sb.events("message", pane).iter().filter(|m| m["text"] == "/clear").count();

    // A Backspace in an empty box is typing that leaves no draft and
    // starts no turn: what remains of the keys that typed the command.
    sb.type_into(&planner, "\x7f");
    sb.type_into(&reviewer, "\x7f");
    let (code, out, err) = sb.mira(Some(&planner), &["--json", "team", "clear"]);
    assert_eq!(code, 0, "team clear: {err}");
    let done: serde_json::Value = serde_json::from_str(&out).unwrap();
    let members = done["members"].as_array().unwrap();
    let of = |name: &str| members.iter().find(|m| m["name"] == name).unwrap().clone();
    assert_eq!(of("planner")["outcome"], "cleared", "the caller's own keys: {}", of("planner"));
    let reviewer_out = of("reviewer");
    assert_eq!(reviewer_out["outcome"], "needs you", "a teammate typed into lately: {reviewer_out}");
    assert!(
        reviewer_out["why"].as_str().is_some_and(|w| w.contains("typing in its pane")),
        "{reviewer_out}"
    );
    sb.wait_for("the lead's /clear", LONG, || (cleared(&planner) == 1).then_some(()));
    sb.wait_for("that turn to end", LONG, || sb.events("turn-done", &planner).into_iter().next());

    // `agent clear` with no name clears the caller itself.
    sb.type_into(&planner, "\x7f");
    let (code, _, err) = sb.mira(Some(&planner), &["agent", "clear"]);
    assert_eq!(code, 0, "agent clear: {err}");
    sb.wait_for("the lead's second /clear", LONG, || (cleared(&planner) == 2).then_some(()));
    assert_eq!(cleared(&reviewer), 0, "nothing typed over the reviewer's keys");
}

/// A team saved, its tab closed, and resumed: a new tab with the same
/// members, each Claude started again on its own conversation. Never while
/// that conversation still runs somewhere, and the same for one agent.
#[test]
fn a_saved_team_resumes_its_conversations() {
    e2e!();
    let mut sb = Sandbox::new("saves");
    sb.write(".mirador/roles/planner.md", "---\nmodel: opus\n---\nYou plan.\n");
    sb.write(".mirador/roles/reviewer.md", "---\nmodel: haiku\n---\nYou review.\n");
    sb.write(
        ".mirador/teams/squad.md",
        "---\nmembers:\n  - role: planner\n    lead: true\n  - role: reviewer\n    count: 2\n---\nShip small.\n",
    );
    sb.launch();
    let first = sb.first_pane();
    let tab = sb.call(Request::TeamStart { title: None, team: "squad".into(), task: None, pane_id: Some(first.clone()), host: None, dir: None, on: None, cwd: None })
        ["tabId"]
        .as_str()
        .unwrap()
        .to_string();
    sb.wait_for("the team", LONG, || sb.member("reviewer-2"));
    let names = ["planner", "reviewer-1", "reviewer-2"];
    let sessions: Vec<String> = names
        .iter()
        .map(|n| {
            let pane = pane_of(&sb, n);
            let hooked = sb.wait_for("each member's session", LONG, || sb.events("hooked", &pane).into_iter().next());
            hooked["session"].as_str().unwrap().to_string()
        })
        .collect();
    let planner = pane_of(&sb, "planner");
    sb.wait_for("the planner's session recorded", LONG, || {
        let (code, _, _) = sb.mira(Some(&planner), &["team", "save"]);
        (code == 0).then_some(())
    });
    let (code, out, err) = sb.mira(Some(&planner), &["agent", "save", "reviewer-1", "--as", "solo"]);
    assert_eq!(code, 0, "agent save: {err}");
    assert!(out.contains("saved solo: reviewer-1"), "{out}");
    let (_, listed, _) = sb.mira(None, &["team", "saves"]);
    assert!(listed.lines().next().is_some_and(|l| l.starts_with("solo ")), "newest first: {listed}");
    assert!(listed.contains("team squad") && listed.contains("planner, reviewer-1, reviewer-2"), "{listed}");

    // Its conversations still run: nothing opens.
    let refused = sb.request(Request::TeamResume { name: "squad".into() }).unwrap_err();
    assert!(refused.contains("still running") && refused.contains(&pane_of(&sb, "planner")), "{refused}");
    let wrong = sb.request(Request::AgentResume { name: "squad".into(), pane_id: None, tab: false }).unwrap_err();
    assert!(wrong.contains("mira team resume squad"), "{wrong}");

    // Ended: one agent comes back beside the first pane, on its own.
    sb.call(Request::CloseTab { tab_id: tab.clone() });
    sb.wait_for("the team gone", LONG, || sb.teams().is_empty().then_some(()));
    let solo = sb.call(Request::AgentResume { name: "solo".into(), pane_id: Some(first.clone()), tab: false })["paneId"]
        .as_str()
        .unwrap()
        .to_string();
    let args = sb.nth_start(&solo, 1);
    assert_eq!(cmux_e2e::flag(&args, "--resume").as_deref(), Some(sessions[1].as_str()), "{args:?}");
    assert_eq!(cmux_e2e::flag(&args, "--model").as_deref(), Some("haiku"));
    sb.wait_for("its session again", LONG, || sb.events("hooked", &solo).into_iter().next());
    let refused = sb.request(Request::TeamResume { name: "squad".into() }).unwrap_err();
    assert!(refused.contains("reviewer-1's in pane") && refused.contains(&solo) && !refused.contains("planner's"), "{refused}");
    sb.call(Request::ClosePane { pane_id: solo });

    // The team, in a tab of its own, every member on its conversation.
    let resumed = sb.wait_for("the team resumed", LONG, || {
        sb.request(Request::TeamResume { name: "squad".into() }).ok().and_then(|v| v["tabId"].as_str().map(String::from))
    });
    assert_ne!(resumed, tab);
    let teams = sb.teams();
    assert_eq!(teams.len(), 1);
    assert_eq!(teams[0]["tabId"], resumed.as_str());
    for (name, session) in names.iter().zip(&sessions) {
        let pane = pane_of(&sb, name);
        let args = sb.nth_start(&pane, 1);
        assert_eq!(cmux_e2e::flag(&args, "--resume").as_deref(), Some(session.as_str()), "{name}: {args:?}");
        assert_eq!(cmux_e2e::flag(&args, "--name").as_deref(), Some(*name));
        let prompt = std::fs::read_to_string(cmux_e2e::flag(&args, "--append-system-prompt-file").unwrap()).unwrap();
        assert!(prompt.contains("# Your team: squad"), "{name}'s prompt passed again: {prompt}");
        sb.wait_for(&format!("{name} running"), LONG, || state(&sb, name).filter(|s| s == "running"));
    }
    let lead = teams[0]["members"].as_array().unwrap().iter().find(|m| m["lead"] == true).map(|m| m["name"].clone());
    assert_eq!(lead, Some("planner".into()));
}

/// A team raises what the person wants and nothing else: a member that
/// needs them, and the lead's turn end once nobody else is working — not
/// every member's every turn end, which bury those two.
#[test]
fn a_team_notifies_only_when_it_needs_the_person_or_has_stopped() {
    e2e!();
    let mut sb = Sandbox::new("teamnotify");
    sb.set_env("E2E_TURN_MS", "4000");
    sb.write(".mirador/roles/planner.md", "---\nmodel: opus\n---\nYou plan.\n");
    sb.write(".mirador/roles/dev.md", "---\nmodel: haiku\n---\nYou build.\n");
    sb.write(".mirador/teams/pair.md", "---\nmembers:\n  - role: planner\n    lead: true\n  - role: dev\n---\nShip small.\n");
    sb.launch();
    let shell = sb.first_pane();
    let tab = sb.call(Request::TeamStart { title: None, team: "pair".into(), task: None, pane_id: Some(shell.clone()), host: None, dir: None, on: None, cwd: None })["tabId"]
        .as_str()
        .unwrap()
        .to_string();
    sb.wait_for("the dev", LONG, || sb.member("dev"));
    let lead = pane_of(&sb, "planner");
    let dev = pane_of(&sb, "dev");
    for pane in [&lead, &dev] {
        sb.wait_for("each member's session", LONG, || sb.events("hooked", pane).into_iter().next());
    }
    // Looking at another tab, so no notification here is read on arrival.
    sb.call(Request::FocusPane { pane_id: shell.clone() });

    // (unread in the team's tab, unread panes) — a hook's notification is
    // handled before its `mira claude-hook` exits, so before the fake agent
    // logs the turn done.
    let notices = |sb: &Sandbox| {
        let snap = sb.snapshot();
        let unread = snap["tabs"].as_array().unwrap().iter().find(|t| t["id"] == tab.as_str()).unwrap()["unread"]
            .as_u64()
            .unwrap();
        let panes: Vec<String> =
            snap["unreadPanes"].as_array().unwrap().iter().map(|p| p.as_str().unwrap().to_string()).collect();
        (unread, panes)
    };
    let send = |from: &str, to: &str, message: &str, force: bool| {
        sb.request(Request::AgentSend { now: false, title: None, to: to.into(), message: message.into(), pane_id: Some(from.into()), force, card: None })
            .unwrap();
    };
    let turns = |sb: &Sandbox, pane: &str| sb.events("turn-done", pane).len();

    // A member's turn end is silent.
    send(&lead, "dev", "build the chart", false);
    sb.wait_for("the dev's turn to end", LONG, || (turns(&sb, &dev) == 1).then_some(()));
    assert_eq!(notices(&sb), (0, vec![]), "a member's turn end raised a notification");

    // A member that needs the person is heard.
    send(&lead, "dev", "please !ask before you push", false);
    sb.wait_for("the dev to need you", LONG, || sb.member("dev").filter(|m| m["status"] == "needsYou"));
    // Its notification is the hook's request after the status's.
    sb.wait_for("the dev's notification", LONG, || (notices(&sb) == (1, vec![dev.clone()])).then_some(()));

    // Released, its turn is silent again.
    send(&lead, "dev", "yes, go ahead", true);
    sb.wait_for("the dev's second turn to end", LONG, || (turns(&sb, &dev) == 2).then_some(()));
    assert_eq!(notices(&sb).0, 1);

    // The lead's turn end, nobody else working: the team has stopped.
    send(&dev, "planner", "done", false);
    sb.wait_for("the lead's turn to end", LONG, || (turns(&sb, &lead) == 1).then_some(()));
    assert_eq!(notices(&sb), (2, vec![dev.clone(), lead.clone()]));

    // The lead's turn end while the dev is mid-turn: it handed work off.
    // The dev starts after the lead and both turns take as long, so the
    // lead's ends first.
    send(&dev, "planner", "and the legend", false);
    sb.wait_for("the lead to work", LONG, || sb.member("planner").filter(|m| m["status"] == "working"));
    send(&lead, "dev", "add the legend", false);
    sb.wait_for("the lead's second turn to end", LONG, || (turns(&sb, &lead) == 2).then_some(()));
    assert_eq!(turns(&sb, &dev), 2, "the dev was still working when the lead's turn ended");
    assert_eq!(notices(&sb).0, 2, "the lead's turn end raised a notification while the dev worked");
    sb.wait_for("the dev's third turn to end", LONG, || (turns(&sb, &dev) == 3).then_some(()));
    assert_eq!(notices(&sb).0, 2, "a member's turn end raised a notification");
}

/// A team handed from one computer to another (#267): exported with the
/// roles and ways it needs — the repository's and the user's, the
/// built-ins only named — then imported into a clean config directory,
/// where it starts.
#[test]
fn an_exported_team_is_imported_and_starts_elsewhere() {
    e2e!();
    let mut from = Sandbox::new("bundlefrom");
    from.write(".mirador/teams/squad.md", "---\nway: ours\nmembers:\n  - role: dev\n    lead: true\n  - role: omakase-worker\n---\nShip small.\n");
    from.write(".mirador/ways/ours.md", "Small steps.\n");
    let roles = from.config.join("mirador/roles");
    std::fs::create_dir_all(&roles).unwrap();
    std::fs::write(roles.join("dev.md"), "---\nmodel: haiku\n---\nYou write code.\n").unwrap();
    from.launch();
    let pane = from.first_pane();
    let bundle = from.root.join("given.json");
    let (code, out, err) = from.mira(Some(&pane), &["team", "export", "squad", "-o", bundle.to_str().unwrap()]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains(bundle.to_str().unwrap()), "{out}");
    // Without -o, beside where it runs, and never over a file there.
    let default = |sb: &Sandbox| sb.mira_command(Some(&pane), &["team", "export", "squad"]).current_dir(&sb.root).output().unwrap();
    assert!(default(&from).status.success());
    assert_eq!(std::fs::read(from.root.join("squad.mirador-team.json")).unwrap(), std::fs::read(&bundle).unwrap());
    let again = default(&from);
    assert!(!again.status.success() && String::from_utf8_lossy(&again.stderr).contains("already exists"));
    from.quit();

    let mut to = Sandbox::new("bundleto");
    to.launch();
    let first = to.first_pane();
    let file = bundle.to_str().unwrap();
    // First what it would do, and nothing written.
    let (code, out, err) = to.mira(Some(&first), &["team", "import", file]);
    assert_ne!(code, 0);
    assert!(err.contains("--yes"), "{err}");
    let team_file = std::path::Path::new("teams").join("squad.md").display().to_string();
    assert!(out.contains("new") && out.contains(&team_file) && out.contains("omakase-worker"), "{out}");
    assert!(out.contains("Role dev: Claude Code; model haiku"), "{out}");
    assert!(!to.config.join("mirador/teams").exists(), "nothing written without --yes");

    let (code, out, err) = to.mira(Some(&first), &["team", "import", file, "--yes"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Installed team `squad`: 3 file(s) written."), "{out}");
    // Changed since, a file is a conflict, which a prefix gets around.
    std::fs::write(to.config.join("mirador/roles/dev.md"), "---\nmodel: haiku\n---\nMine now.\n").unwrap();
    let (code, out, err) = to.mira(Some(&first), &["team", "import", file]);
    assert_ne!(code, 0);
    assert!(out.contains("conflict") && err.contains("--rename <prefix>"), "{out}{err}");
    std::fs::write(to.config.join("mirador/roles/dev.md"), "---\nmodel: haiku\n---\nYou write code.\n").unwrap();

    to.call(Request::TeamStart {
        title: None,
        team: "squad".into(),
        task: Some("go".into()),
        pane_id: Some(first),
        host: None,
        dir: None,
        on: None,
        cwd: None,
    });
    for name in ["dev", "omakase-worker"] {
        to.wait_for(&format!("{name} running"), LONG, || state(&to, name).filter(|s| s == "running"));
    }
    let dev = to.nth_start(&pane_of(&to, "dev"), 1);
    assert_eq!(cmux_e2e::flag(&dev, "--model").as_deref(), Some("haiku"));
    let prompt = std::fs::read_to_string(cmux_e2e::flag(&dev, "--append-system-prompt-file").unwrap()).unwrap();
    assert!(prompt.contains("You write code.") && prompt.contains("Small steps."), "{prompt}");
}

/// Every Claude Code member may run the `mira` a team talks with, as its
/// team section spells it, with no permission prompt (#322) — and one
/// whose role says `mira: false` is asked first, as before.
#[test]
fn a_member_runs_mira_unasked_unless_its_role_says_not_to() {
    e2e!();
    let mut sb = Sandbox::new("teammira");
    sb.write(".mirador/roles/talker.md", "---\nmodel: opus\n---\nYou plan.\n");
    sb.write(".mirador/roles/quiet.md", "---\nmodel: haiku\nmira: false\n---\nYou ask first.\n");
    sb.write(".mirador/roles/listener.md", "---\nmodel: haiku\n---\nYou listen.\n");
    sb.write(
        ".mirador/teams/trio.md",
        "---\nmembers:\n  - role: talker\n    lead: true\n  - role: quiet\n  - role: listener\n---\nTalk.\n",
    );
    sb.launch();
    let shell = sb.first_pane();
    sb.call(Request::TeamStart { title: None, team: "trio".into(), task: None, pane_id: Some(shell), host: None, dir: None, on: None, cwd: None });
    sb.wait_for("the listener", LONG, || sb.member("listener"));
    let (talker, quiet, listener) = (pane_of(&sb, "talker"), pane_of(&sb, "quiet"), pane_of(&sb, "listener"));
    for pane in [&talker, &quiet, &listener] {
        sb.wait_for("each member's session", LONG, || sb.events("hooked", pane).into_iter().next());
    }
    // `mira` as the team section names it: the app's, by its path, quoted
    // for the shell.
    let prompt = std::fs::read_to_string(cmux_e2e::flag(&sb.nth_start(&talker, 1), "--append-system-prompt-file").unwrap()).unwrap();
    let send = " agent send <name> ";
    let mira = prompt
        .find(send)
        .and_then(|end| prompt[..end].rfind('`').map(|start| prompt[start + 1..end].to_string()))
        .unwrap_or_else(|| sb.fail(&format!("no `agent send` in the team section: {prompt}")));
    assert!(mira.contains('/'), "mira by its path: {mira}");
    let heard = |sb: &Sandbox, text: &str| sb.events("message", &listener).iter().any(|e| e["text"].as_str().is_some_and(|t| t.contains(text)));

    sb.type_into(&talker, &format!("!sh {mira} agent send listener hello-from-talker\r"));
    sb.wait_for("the listener to hear the talker", LONG, || heard(&sb, "hello-from-talker").then_some(()));
    let verdicts: Vec<String> = sb.events("bash", &talker).iter().map(|e| e["verdict"].as_str().unwrap().to_string()).collect();
    assert_eq!(verdicts, ["allow"]);
    assert_ne!(sb.member("talker").unwrap()["status"], "needsYou");

    sb.type_into(&quiet, &format!("!sh {mira} agent send listener hello-from-quiet\r"));
    sb.wait_for("the quiet one to ask", LONG, || sb.member("quiet").filter(|m| m["status"] == "needsYou"));
    let verdicts: Vec<String> = sb.events("bash", &quiet).iter().map(|e| e["verdict"].as_str().unwrap().to_string()).collect();
    assert_eq!(verdicts, ["ask"]);
    assert!(sb.events("bash-ran", &quiet).is_empty(), "it ran without asking");
    assert!(!heard(&sb, "hello-from-quiet"), "the listener heard what was never allowed");
}
