//! What a Claude Code role may use: its MCP servers, plugins, skills and
//! permission rules, given to Claude Code as one settings file
//! (`--settings`), the highest-priority settings it reads.
//!
//! - `mcp: [a, b]` → `allowedMcpServers`, which keeps every other server
//!   from loading, wherever it is configured: the project's `.mcp.json`,
//!   the user's, a plugin's, a claude.ai connector. An empty list leaves
//!   none.
//! - `plugins: [a]` → `enabledPlugins`, every other installed plugin set
//!   to `false`.
//! - `skills: [a]` → `skillOverrides`, every other skill set to
//!   `user-invocable-only`: the agent no longer sees it, and you can still
//!   type `/name` yourself.
//! - `tools` → `permissions.allow` / `permissions.deny`.
//! - and, unless the role says `mira: false`, [`mira_rules`]: after its
//!   own `allow`, the `mira` a team talks and reports with, unasked, and
//!   in `permissions.ask` the `--force` that would answer another pane's
//!   prompt. Deny beats allow in Claude Code, so a role's `tools.deny` can
//!   still take back one of them (`Bash(mira team clear *)`).
//!
//! The last two lists name what to *keep*, but Claude Code's settings only
//! turn things off one name at a time — so Mirador needs every name there
//! is. It asks Claude Code itself: a `-p` session in `stream-json` prints
//! an `init` event listing its skills and plugins before it calls a model,
//! and is killed on reading it ([`probe`]). Reading them off disk instead
//! would miss the skills that are built in or come from an account.

use std::path::Path;

use cmux_protocol::{AgentRole, Harness};
use serde_json::{json, Map, Value};

/// The skills and plugins a Claude Code would load in some directory.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Inventory {
    pub skills: Vec<String>,
    /// `(name, source)`: `source` is `name@marketplace`, the key
    /// `enabledPlugins` takes. Claude Code's own (`@builtin`) are left out:
    /// they are not the user's to turn off.
    pub plugins: Vec<(String, String)>,
}

/// The `mira` subcommands any Claude Code agent Mirador starts may run
/// without a permission prompt: what a team needs to talk to its members,
/// wait on them, see them and report. A repository's role gets these too,
/// so whatever types into a pane or starts or ends something — `send-input`,
/// `new-tab`, `run`, `agent new`, `team start`, `browser`, `quit` — stays
/// behind the prompt. So does [`MIRA_ASKED`]'s `--force`, which these
/// would allow otherwise.
const MIRA_ALLOWED: &[&str] = &[
    "agent send",
    "agent wait",
    "agent list",
    "agent activity",
    "agent history",
    "agent trail",
    "agent roles",
    "team list",
    "team clear",
    "task",
    "notify",
    "read-screen",
    "list-tabs",
];

/// The allowed subcommands whose `--force` types into a pane that is
/// asking for permission — it answers another member's prompt, and two
/// members could approve each other's. Claude Code's `ask` beats its
/// `allow` and, unlike `deny`, still lets the person say yes. Neither has
/// a short flag; a message that merely contains `--force` asks too, which
/// is the safe side to be wrong on.
const MIRA_ASKED: &[&str] = &["agent send", "team clear"];

/// Mirador's default permission rules for `mira`: [`mira_rules`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MiraRules {
    pub allow: Vec<String>,
    pub ask: Vec<String>,
}

/// The rules for [`MIRA_ALLOWED`] and [`MIRA_ASKED`], for `mira` on the
/// PATH and for the binary at `mira`, spelled as is and as `quote` writes
/// it: the team section names the path quoted, and Claude Code's
/// permissions docs are silent on whether quotes are stripped before a
/// rule is matched. Those docs (Wildcard patterns) do say that a `*` at
/// the end, after a space, also matches the bare command — `Bash(git log
/// *)` matches `git log` — when it is the rule's only wildcard, as in
/// every allow rule here.
pub fn mira_rules(mira: Option<&Path>, quote: impl Fn(&str) -> String) -> MiraRules {
    let mut spellings = vec!["mira".to_string()];
    if let Some(path) = mira {
        let path = path.to_string_lossy();
        spellings.push(path.to_string());
        spellings.push(quote(&path));
    }
    spellings.dedup();
    let rules = |subs: &[&str], pattern: &str| -> Vec<String> {
        spellings
            .iter()
            .flat_map(|s| subs.iter().map(move |sub| format!("Bash({s} {sub} {pattern})")))
            .collect()
    };
    MiraRules { allow: rules(MIRA_ALLOWED, "*"), ask: rules(MIRA_ASKED, "*--force*") }
}

/// Whether starting `role` needs an [`Inventory`].
pub fn needs_inventory(role: &AgentRole) -> bool {
    role.harness == Harness::Claude && (role.skills.is_some() || role.plugins.is_some())
}

/// Whether `role`'s settings hold its agent back — MCP servers, plugins,
/// skills or tools — and so whether it may not start without them. The
/// `mira` rules every Claude Code is given only hand out: an agent that
/// lost them asks before each `mira`, and is no less safe.
pub fn limits(role: &AgentRole) -> bool {
    role.harness == Harness::Claude
        && (role.mcp.is_some() || role.plugins.is_some() || role.skills.is_some() || role.tools.is_some())
}

/// The inventory in one line of `stream-json` output, if it is the `init`
/// event.
pub fn parse_init(line: &str) -> Option<Inventory> {
    let event: Value = serde_json::from_str(line).ok()?;
    if event["type"] != "system" || event["subtype"] != "init" {
        return None;
    }
    let skills = event["skills"]
        .as_array()?
        .iter()
        .filter_map(|s| s.as_str().map(String::from))
        .collect();
    let plugins = event["plugins"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let source = p["source"].as_str()?;
            (p["path"] != "builtin" && !source.ends_with("@builtin"))
                .then(|| (p["name"].as_str().unwrap_or(source).to_string(), source.to_string()))
        })
        .collect();
    Some(Inventory { skills, plugins })
}

/// The settings that hold `role` to what it lists. `inventory` is needed
/// when it lists skills or plugins ([`needs_inventory`]). A name that
/// matches nothing is an error, not a quiet "none": it is a typo, or
/// something this machine does not have, and either way the role is not
/// what its author meant. `mira` ([`mira_rules`]) comes after the role's
/// own rules, unless it says `mira: false`.
pub fn settings(role: &AgentRole, inventory: Option<&Inventory>, mira: &MiraRules) -> Result<Value, String> {
    let mut out = Map::new();
    if let Some(servers) = &role.mcp {
        let allowed: Vec<Value> = servers.iter().map(|s| json!({ "serverName": s })).collect();
        out.insert("allowedMcpServers".into(), Value::Array(allowed));
    }
    if let Some(wanted) = &role.plugins {
        let inventory = inventory.ok_or("no inventory of plugins")?;
        let keep = |(name, source): &(String, String)| wanted.iter().any(|w| w == name || w == source);
        if let Some(missing) = wanted
            .iter()
            .find(|w| !inventory.plugins.iter().any(|(n, s)| *w == n || *w == s))
        {
            return Err(unknown("plugin", missing, inventory.plugins.iter().map(|(_, s)| s.as_str())));
        }
        let off: Map<String, Value> = inventory
            .plugins
            .iter()
            .filter(|p| !keep(p))
            .map(|(_, source)| (source.clone(), Value::Bool(false)))
            .collect();
        out.insert("enabledPlugins".into(), Value::Object(off));
    }
    if let Some(wanted) = &role.skills {
        let inventory = inventory.ok_or("no inventory of skills")?;
        if let Some(missing) = wanted.iter().find(|w| !inventory.skills.iter().any(|s| names_skill(s, w))) {
            return Err(unknown("skill", missing, inventory.skills.iter().map(String::as_str)));
        }
        let hidden: Map<String, Value> = inventory
            .skills
            .iter()
            .filter(|s| !wanted.iter().any(|w| names_skill(s, w)))
            .map(|s| (s.clone(), Value::from("user-invocable-only")))
            .collect();
        out.insert("skillOverrides".into(), Value::Object(hidden));
    }
    let mut out = Value::Object(out);
    if let Some(tools) = &role.tools {
        add_rules(&mut out, "allow", &tools.allow)?;
        add_rules(&mut out, "deny", &tools.deny)?;
    }
    if role.mira != Some(false) {
        add_mira_rules(&mut out, mira)?;
    }
    Ok(out)
}

/// Adds `mira` to the permission rules `settings` already has, after
/// them: an agent on a remote calls that computer's `mira`, by a path
/// this one's file does not name.
pub fn add_mira_rules(settings: &mut Value, mira: &MiraRules) -> Result<(), String> {
    add_rules(settings, "allow", &mira.allow)?;
    add_rules(settings, "ask", &mira.ask)
}

/// Appends `rules` to `permissions.<list>`; adds no empty list.
fn add_rules(settings: &mut Value, list: &str, rules: &[String]) -> Result<(), String> {
    if rules.is_empty() {
        return Ok(());
    }
    let permissions = settings
        .as_object_mut()
        .ok_or("the settings are not an object")?
        .entry("permissions")
        .or_insert(json!({}));
    let list = permissions
        .as_object_mut()
        .ok_or("the settings' permissions are not an object")?
        .entry(list)
        .or_insert(json!([]))
        .as_array_mut()
        .ok_or_else(|| format!("the settings' `permissions.{list}` is not a list"))?;
    list.extend(rules.iter().cloned().map(Value::from));
    Ok(())
}

fn unknown<'a>(kind: &str, name: &str, have: impl Iterator<Item = &'a str>) -> String {
    let mut have: Vec<&str> = have.collect();
    have.sort_unstable();
    have.dedup();
    let list = if have.is_empty() { "none".to_string() } else { have.join(", ") };
    format!("no {kind} `{name}` here (Claude Code has: {list})")
}

/// Whether `skill`, as Claude Code lists it, is the one a role names
/// `wanted`. `pdf` names `anthropic-skills:pdf` too: the qualified name
/// is the account's, and a role shared through a repository cannot know it.
pub fn names_skill(skill: &str, wanted: &str) -> bool {
    skill == wanted || skill.rsplit_once(':').is_some_and(|(_, bare)| bare == wanted)
}

/// Asks the Claude Code on `path` (the PATH to find it on; the app's own
/// when `None`) what it would load in `cwd`. No hooks run, no MCP server
/// starts, no session is saved, and no model is called: the process is
/// killed on its first event.
pub fn probe(cwd: Option<&Path>, path: Option<&str>) -> Result<Inventory, String> {
    use std::io::{BufRead, BufReader, Read};
    use std::process::Stdio;

    let mut cmd = crate::proc::command("claude");
    cmd.args([
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--no-session-persistence",
        "--strict-mcp-config",
        "--settings",
        r#"{"disableAllHooks":true}"#,
        "list",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    if let Some(cwd) = cwd.filter(|c| c.is_dir()) {
        cmd.current_dir(cwd);
    }
    if let Some(path) = path {
        cmd.env("PATH", path);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("could not run `claude` to list its skills and plugins: {e}"))?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let mut stderr = child.stderr.take().ok_or("no stderr")?;

    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(inventory) = parse_init(&line) {
                let _ = tx.send(inventory);
                return;
            }
        }
    });
    let found = rx.recv_timeout(std::time::Duration::from_secs(20));
    let _ = child.kill();
    let _ = child.wait();
    found.map_err(|_| {
        let mut err = String::new();
        let _ = stderr.read_to_string(&mut err);
        let err = err.trim();
        format!(
            "`claude` did not list its skills and plugins{}",
            if err.is_empty() { String::new() } else { format!(": {}", err.lines().last().unwrap_or(err)) }
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cmux_protocol::ToolRules;

    const INIT: &str = r#"{"type":"system","subtype":"init","skills":["banana","dataviz","loop","anthropic-skills:pdf","rust:fmt"],"plugins":[{"name":"rust-analyzer-lsp","path":"/p/rust","source":"rust-analyzer-lsp@claude-plugins-official"},{"name":"cc-plugin-telemetry","path":"builtin","source":"cc-plugin-telemetry@builtin"},{"name":"rust","path":"/p/r","source":"rust@market"}],"mcp_servers":[]}"#;

    fn role() -> AgentRole {
        AgentRole { name: "r".into(), ..Default::default() }
    }

    #[test]
    fn reads_the_init_event() {
        let inv = parse_init(INIT).unwrap();
        assert_eq!(inv.skills.len(), 5);
        assert_eq!(
            inv.plugins,
            [
                ("rust-analyzer-lsp".to_string(), "rust-analyzer-lsp@claude-plugins-official".to_string()),
                ("rust".to_string(), "rust@market".to_string())
            ]
        );
        assert_eq!(parse_init(r#"{"type":"assistant"}"#), None);
        assert_eq!(parse_init("not json"), None);
    }

    #[test]
    fn keeps_only_what_the_role_lists() {
        let inv = parse_init(INIT).unwrap();
        let r = AgentRole {
            mcp: Some(vec!["github".into()]),
            plugins: Some(vec!["rust".into()]),
            skills: Some(vec!["pdf".into(), "banana".into()]),
            tools: Some(ToolRules { allow: vec![], deny: vec!["Bash(git push *)".into()] }),
            ..role()
        };
        let s = settings(&r, Some(&inv), &MiraRules::default()).unwrap();
        assert_eq!(s["allowedMcpServers"], json!([{ "serverName": "github" }]));
        // Claude Code's own plugins are not the role's to turn off.
        assert_eq!(s["enabledPlugins"], json!({ "rust-analyzer-lsp@claude-plugins-official": false }));
        // `pdf` keeps the account's `anthropic-skills:pdf`; the rest — the
        // plugin's skill included — the agent no longer sees.
        assert_eq!(
            s["skillOverrides"],
            json!({ "dataviz": "user-invocable-only", "loop": "user-invocable-only", "rust:fmt": "user-invocable-only" })
        );
        assert_eq!(s["permissions"], json!({ "deny": ["Bash(git push *)"] }));
    }

    #[test]
    fn an_empty_list_is_none_and_an_absent_one_is_everything() {
        let inv = parse_init(INIT).unwrap();
        let none = AgentRole { mcp: Some(vec![]), plugins: Some(vec![]), skills: Some(vec![]), ..role() };
        let s = settings(&none, Some(&inv), &MiraRules::default()).unwrap();
        assert_eq!(s["allowedMcpServers"], json!([]));
        assert_eq!(s["enabledPlugins"].as_object().unwrap().len(), 2);
        assert_eq!(s["skillOverrides"].as_object().unwrap().len(), 5);
        assert_eq!(settings(&role(), None, &MiraRules::default()).unwrap(), json!({}));
        assert!(!limits(&role()));
        assert!(!limits(&AgentRole { mira: Some(false), ..role() }));
        assert!(limits(&AgentRole { tools: Some(ToolRules::default()), ..role() }));
        assert!(!limits(&AgentRole { harness: Harness::Codex, tools: Some(ToolRules::default()), ..role() }));
        assert!(!needs_inventory(&AgentRole { mcp: Some(vec![]), ..role() }));
        assert!(needs_inventory(&AgentRole { skills: Some(vec![]), ..role() }));
    }

    #[test]
    fn a_name_that_matches_nothing_is_an_error() {
        let inv = parse_init(INIT).unwrap();
        let typo = AgentRole { skills: Some(vec!["pfd".into()]), ..role() };
        let err = settings(&typo, Some(&inv), &MiraRules::default()).unwrap_err();
        assert!(err.contains("no skill `pfd`") && err.contains("anthropic-skills:pdf"), "{err}");
        let gone = AgentRole { plugins: Some(vec!["nope".into()]), ..role() };
        assert!(settings(&gone, Some(&inv), &MiraRules::default()).unwrap_err().contains("no plugin `nope`"));
        // By its full name too.
        let full = AgentRole { plugins: Some(vec!["rust@market".into()]), ..role() };
        assert_eq!(
            settings(&full, Some(&inv), &MiraRules::default()).unwrap()["enabledPlugins"],
            json!({ "rust-analyzer-lsp@claude-plugins-official": false })
        );
    }

    fn mira_path() -> std::path::PathBuf {
        std::env::temp_dir().join("Mira Dir").join("mira")
    }

    fn rules() -> MiraRules {
        mira_rules(Some(&mira_path()), |p| format!("'{p}'"))
    }

    #[test]
    fn mira_is_allowed_bare_by_its_path_and_quoted() {
        let path = mira_path().to_string_lossy().into_owned();
        let r = rules();
        assert_eq!(r.allow.len(), 3 * MIRA_ALLOWED.len());
        for spelling in ["mira".to_string(), path.clone(), format!("'{path}'")] {
            assert!(r.allow.contains(&format!("Bash({spelling} agent send *)")), "{spelling}: {r:?}");
            assert!(r.allow.contains(&format!("Bash({spelling} list-tabs *)")), "{spelling}: {r:?}");
        }
        // Whatever types into a pane or starts something still asks.
        let r = r.allow;
        assert!(!r.iter().any(|x| x.contains("send-input") || x.contains("agent new") || x.contains("team start")));
        // No path, or one quoting leaves alone: each spelling once.
        assert_eq!(mira_rules(None, |p| p.to_string()).allow.len(), MIRA_ALLOWED.len());
        assert_eq!(mira_rules(Some(&mira_path()), |p| p.to_string()).allow.len(), 2 * MIRA_ALLOWED.len());
    }

    /// `--force` answers another pane's permission prompt: two members
    /// must not approve each other's, so it asks, in every spelling.
    #[test]
    fn force_asks_in_every_spelling() {
        let path = mira_path().to_string_lossy().into_owned();
        let r = rules();
        assert_eq!(r.ask.len(), 3 * 2);
        for spelling in ["mira".to_string(), path.clone(), format!("'{path}'")] {
            assert!(r.ask.contains(&format!("Bash({spelling} agent send *--force*)")), "{spelling}: {r:?}");
            assert!(r.ask.contains(&format!("Bash({spelling} team clear *--force*)")), "{spelling}: {r:?}");
        }
        let s = settings(&role(), None, &r).unwrap();
        assert_eq!(s["permissions"]["ask"], json!(r.ask));
    }

    #[test]
    fn a_role_with_no_tools_is_allowed_mira() {
        let s = settings(&role(), None, &rules()).unwrap();
        assert_eq!(s["permissions"], json!({ "allow": rules().allow, "ask": rules().ask }));
    }

    #[test]
    fn mira_comes_after_the_roles_own_rules_and_its_deny_is_kept() {
        let r = AgentRole {
            tools: Some(ToolRules { allow: vec!["Bash(npm test)".into()], deny: vec!["Bash(mira team clear *)".into()] }),
            ..role()
        };
        let s = settings(&r, None, &rules()).unwrap();
        let allow: Vec<String> = serde_json::from_value(s["permissions"]["allow"].clone()).unwrap();
        assert_eq!(allow[0], "Bash(npm test)");
        assert_eq!(allow[1..], rules().allow[..]);
        // Claude Code's deny beats its allow: the finer way to opt out.
        assert!(allow.contains(&"Bash(mira team clear *)".to_string()));
        assert_eq!(s["permissions"]["deny"], json!(["Bash(mira team clear *)"]));
    }

    #[test]
    fn mira_false_leaves_mira_behind_the_prompt() {
        let off = AgentRole { mira: Some(false), ..role() };
        assert_eq!(settings(&off, None, &rules()).unwrap(), json!({}));
        let denying = AgentRole { tools: Some(ToolRules { allow: vec![], deny: vec!["Read".into()] }), ..off };
        assert_eq!(settings(&denying, None, &rules()).unwrap()["permissions"], json!({ "deny": ["Read"] }));
    }

    /// A repository's role gets the default too (`roles` still refuses it
    /// a `tools.allow` of its own): the default is Mirador's.
    #[test]
    fn a_repository_role_gets_the_default() {
        let theirs = AgentRole { source: cmux_protocol::RoleSource::Repo, ..role() };
        let s = settings(&theirs, None, &rules()).unwrap();
        assert_eq!(s["permissions"], json!({ "allow": rules().allow, "ask": rules().ask }));
    }

    /// An agent on a remote is allowed the `mira` there too, after what
    /// this computer's file already allows.
    #[test]
    fn a_remotes_mira_is_added_after_the_rules_there() {
        let mut s = settings(&role(), None, &rules()).unwrap();
        let theirs = mira_rules(Some(Path::new("/home/me/.mirador/bin/mira")), |p| format!("'{p}'"));
        add_mira_rules(&mut s, &theirs).unwrap();
        let allow: Vec<String> = serde_json::from_value(s["permissions"]["allow"].clone()).unwrap();
        assert_eq!(allow[..rules().allow.len()], rules().allow[..]);
        assert!(allow.contains(&"Bash('/home/me/.mirador/bin/mira' agent send *)".to_string()), "{allow:?}");
        let ask: Vec<String> = serde_json::from_value(s["permissions"]["ask"].clone()).unwrap();
        assert!(ask.contains(&"Bash(/home/me/.mirador/bin/mira team clear *--force*)".to_string()), "{ask:?}");
        // Into an empty file, and never into one that is not settings.
        let mut empty = json!({});
        add_mira_rules(&mut empty, &theirs).unwrap();
        assert_eq!(empty["permissions"]["allow"], json!(theirs.allow));
        assert!(add_mira_rules(&mut json!({ "permissions": { "allow": "Bash" } }), &theirs).is_err());
    }
}
