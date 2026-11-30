//! Account usage with more than one Claude Code account: one configured in
//! mirador.json, one found only because an agent runs with its
//! `CLAUDE_CONFIG_DIR`. Skipped unless `MIRA_E2E=1`.

use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cmux_e2e::{e2e, Sandbox};
use cmux_protocol::Request;
use serde_json::{json, Value};

const LONG: Duration = Duration::from_secs(45);

/// A Claude Code config directory at `dir`, signed in to `plan` as `email`
/// of `org`, with one reply of `input` tokens just now.
fn claude_account(dir: &Path, plan: &str, org: &str, email: &str, input: u64) {
    std::fs::create_dir_all(dir.join("projects/-repo")).unwrap();
    let account = json!({ "oauthAccount": {
        "organizationType": plan, "organizationName": org, "emailAddress": email,
    } });
    std::fs::write(dir.join(".claude.json"), account.to_string()).unwrap();
    let reply = json!({
        "type": "assistant",
        "timestamp": cmux_e2e::timestamp(),
        "message": { "id": format!("msg-{input}"), "model": "claude-opus-5-5",
                     "usage": { "input_tokens": input, "output_tokens": 1 } },
    });
    std::fs::write(dir.join("projects/-repo/s1.jsonl"), format!("{reply}\n")).unwrap();
}

/// The Claude rows `mira usage` gives.
fn claude_rows(sb: &Sandbox) -> Vec<Value> {
    let accounts = sb.call(Request::Usage)["accounts"].as_array().cloned().unwrap_or_default();
    accounts.into_iter().filter(|a| a["harness"] == "claude").collect()
}

fn row<'a>(rows: &'a [Value], dir: &Path) -> &'a Value {
    let dir = dir.display().to_string();
    rows.iter().find(|r| r["configDir"] == dir.as_str()).unwrap_or_else(|| panic!("no row for {dir}: {rows:#?}"))
}

fn input_5h(row: &Value) -> u64 {
    row["fiveHours"]["input"].as_u64().unwrap()
}

#[test]
fn each_claude_account_has_its_own_row_limits_and_agents() {
    e2e!();
    let mut sb = Sandbox::new("accounts");
    let work = sb.root.join("claude-work");
    let mine = sb.root.join("claude-mine");
    claude_account(&work, "claude_team", "Acme Corp", "me@acme.example", 300);
    claude_account(&mine, "claude_max", "me@mail.example's Organization", "me@mail.example", 40);
    let cfg_path = sb.config.join("mirador/mirador.json");
    let mut cfg: Value = serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
    cfg["claudeAccounts"] = json!([{ "name": "Work", "configDir": work }]);
    std::fs::write(&cfg_path, cfg.to_string()).unwrap();
    sb.launch();

    // Work's status line, as Claude Code runs it on that account.
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    let line = json!({ "rate_limits": {
        "five_hour": { "used_percentage": 37, "resets_at": now + 3600 },
        "seven_day": { "used_percentage": 12, "resets_at": now + 86400 },
    } });
    let mut statusline = sb
        .mira_command(None, &["claude-statusline"])
        .env("CLAUDE_CONFIG_DIR", &work)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    statusline.stdin.take().unwrap().write_all(line.to_string().as_bytes()).unwrap();
    assert!(statusline.wait().unwrap().success());

    // The personal account is configured nowhere: an agent runs on it.
    let pane = sb.first_pane();
    sb.type_into(&pane, &format!("CLAUDE_CONFIG_DIR='{}' claude --model e2e\r", mine.display()));
    let agent = sb.wait_for("the agent on the personal account", LONG, || {
        let agents = sb.call(Request::AgentList)["agents"].as_array().cloned().unwrap_or_default();
        agents.into_iter().find(|a| a["paneId"] == pane.as_str() && a["claudeConfigDir"] != Value::Null)
    });
    assert_eq!(agent["claudeConfigDir"], mine.display().to_string());
    assert_eq!(agent["account"], "mail.example", "its domain, not its email: {agent:#}");

    let rows = sb.wait_for("a row for each account", LONG, || {
        let rows = claude_rows(&sb);
        (rows.len() == 3).then_some(rows)
    });
    // The default first: the sandbox's ~/.claude, signed in nowhere.
    assert_eq!(rows[0]["configDir"], sb.home.join(".claude").display().to_string());
    assert_eq!(rows[0]["login"], "none");
    assert_eq!(rows[0]["limits"], json!([]));

    let w = row(&rows, &work);
    assert_eq!((&w["plan"], &w["label"]), (&json!("claude_team"), &json!("Work")));
    assert_eq!(input_5h(w), 300);
    let limits: Vec<(String, f64)> = w["limits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| (l["name"].as_str().unwrap().to_string(), l["usedPercent"].as_f64().unwrap()))
        .collect();
    assert_eq!(limits, [("5h".to_string(), 37.0), ("weekly".to_string(), 12.0)], "{w:#}");

    let m = row(&rows, &mine);
    assert_eq!((&m["plan"], &m["label"]), (&json!("claude_max"), &json!("mail.example")));
    assert_eq!(input_5h(m), 40);
    assert_eq!(m["limits"], json!([]), "none of Work's limits: {m:#}");

    // Setup wraps the status line of the default account and the
    // configured one alike.
    let (code, out, err) = sb.mira(None, &["hooks", "setup"]);
    assert_eq!(code, 0, "{out}{err}");
    for dir in [sb.home.join(".claude"), work.clone()] {
        let settings: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
        let command = settings["statusLine"]["command"].as_str().unwrap_or_default();
        assert!(command.contains("claude-statusline"), "{}: {settings:#}", dir.display());
    }
    sb.quit();
}
