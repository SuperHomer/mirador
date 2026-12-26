//! Team shops: a shop is a git repository of teams, on any host, that
//! Mirador reads with plain `git` (the format is the official shop's
//! README, <https://github.com/SuperHomer/mirador-teams>).
//!
//! A shop's URL comes from the person or from a shared link, and goes to
//! `git` as an argument. Some forms make git run a command rather than
//! fetch (`ext::sh -c …`), read a local path, or hand ssh an option
//! (`-oProxyCommand=…` as a host), so only the remote forms below pass.
//!
//! A shop's files are read as text from a fetch and turned into types
//! here, by the format's rules; nothing from them is used unparsed.

use std::collections::BTreeSet;

use cmux_protocol::{ShopInfo, ShopTeam};
use serde::Deserialize;

use crate::roles::is_name;
use crate::team_bundle::MAX_TEXT;

/// The shop format this Mirador reads: `miradorShop`, `miradorShopIndex`.
const VERSION: u64 = 1;

const ACCEPTED: &str = "a shop is a git remote: https://host/path, ssh://[user@]host[:port]/path or user@host:path";

/// Whether `url` is a remote a shop may be fetched from: `https://`,
/// `ssh://` or scp-like `user@host:path`. Anything else is refused with
/// why, and the forms that are accepted.
pub fn check_url(url: &str) -> Result<(), String> {
    let refuse = |why: &str| Err(format!("{why}: {ACCEPTED}"));
    if url.is_empty() {
        return refuse("no URL");
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return refuse("a URL has no spaces or control characters");
    }
    if url.starts_with('-') {
        return refuse("a URL cannot start with `-`");
    }
    // `<transport>::<address>` runs a remote helper: `ext::` a command.
    if let Some((transport, _)) = url.split_once("::") {
        if !transport.is_empty() && transport.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
            return refuse(&format!("`{transport}::` is a git transport, not a remote"));
        }
    }
    if let Some((scheme, rest)) = url.split_once("://") {
        return match scheme {
            "https" | "ssh" => remote(rest).or_else(|why| refuse(&why)),
            _ => refuse(&format!("`{scheme}://` is not https or ssh")),
        };
    }
    // scp-like, which git takes only when no `/` comes before the `:`.
    // The `user@` is required: `C:\x` would otherwise be host `C`.
    match url.split_once(':') {
        Some((left, path)) if !left.contains('/') && left.contains('@') => {
            let (user, host) = left.split_once('@').unwrap_or_default();
            if user.is_empty() || host.is_empty() || path.is_empty() {
                return refuse("user@host:path needs a user, a host and a path");
            }
            names(user, host).or_else(|why| refuse(&why))
        }
        _ => refuse("a local path is not a shop"),
    }
}

/// The part after `https://` or `ssh://`: `[user@]host[:port]/path`.
fn remote(rest: &str) -> Result<(), String> {
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    // git decodes an ssh:// URL before splitting it, so `%2D` is a `-`.
    if authority.contains('%') {
        return Err("a user or host cannot be percent-encoded".into());
    }
    let (user, host_port) = authority.rsplit_once('@').unwrap_or(("", authority));
    let (host, port) = host_port.split_once(':').unwrap_or((host_port, ""));
    if host.is_empty() {
        return Err("the URL has no host".into());
    }
    if host_port.contains(':') && (port.is_empty() || !port.chars().all(|c| c.is_ascii_digit())) {
        return Err(format!("`{port}` is not a port"));
    }
    if path.is_empty() {
        return Err("the URL has no path".into());
    }
    if user.contains(':') {
        return Err("a URL takes no password: use a git credential helper".into());
    }
    names(user, host)
}

/// ssh takes a host or user beginning with `-` as an option.
fn names(user: &str, host: &str) -> Result<(), String> {
    if user.starts_with('-') || host.starts_with('-') {
        return Err("a user or host cannot start with `-`".into());
    }
    Ok(())
}

/// A team's `team.json`: what people see of its version, and what it
/// needs that it does not carry.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamMeta {
    pub version: String,
    pub description: String,
    /// An SPDX id overriding the shop's.
    #[serde(default)]
    pub license: Option<String>,
    /// Skills the user must already have.
    #[serde(default)]
    pub required_skills: Vec<String>,
}

/// A shop's `shop.json`.
pub fn parse_shop(text: &str) -> Result<ShopInfo, String> {
    let value = versioned("shop.json", "miradorShop", text)?;
    let shop: ShopInfo = serde_json::from_value(value).map_err(|e| format!("shop.json: {e}"))?;
    if !is_name(&shop.name) {
        return Err(format!("shop.json: `{}` is not a shop name", shop.name));
    }
    license("shop.json", &shop.license)?;
    Ok(shop)
}

/// A shop's `index.json`: its teams, as listed for browsing.
pub fn parse_index(text: &str) -> Result<Vec<ShopTeam>, String> {
    #[derive(Deserialize)]
    struct Index {
        teams: Vec<ShopTeam>,
    }
    let value = versioned("index.json", "miradorShopIndex", text)?;
    let index: Index = serde_json::from_value(value).map_err(|e| format!("index.json: {e}"))?;
    let mut seen = BTreeSet::new();
    for team in &index.teams {
        if !is_name(&team.name) {
            return Err(format!("index.json: `{}` is not a team name", team.name));
        }
        if team.path != format!("teams/{}", team.name) {
            return Err(format!("index.json: team `{}` is at `{}`, not `teams/{}`", team.name, team.path, team.name));
        }
        if !seen.insert(team.name.as_str()) {
            return Err(format!("index.json: team `{}` is listed twice", team.name));
        }
        version("index.json", &team.version)?;
        license("index.json", &team.license)?;
        if let Some(m) = team.members.iter().find(|m| !is_name(&m.name) || !is_name(&m.role)) {
            return Err(format!("index.json: team `{}` has a member `{}` on role `{}`: not plain names", team.name, m.name, m.role));
        }
    }
    Ok(index.teams)
}

/// A team folder's `team.json`.
pub fn parse_team_meta(text: &str) -> Result<TeamMeta, String> {
    let value = capped("team.json", text)?;
    let meta: TeamMeta = serde_json::from_value(value).map_err(|e| format!("team.json: {e}"))?;
    version("team.json", &meta.version)?;
    if let Some(l) = &meta.license {
        license("team.json", l)?;
    }
    if let Some(skill) = meta.required_skills.iter().find(|s| !is_name(s)) {
        return Err(format!("team.json: `{skill}` in `requiredSkills` is not a skill name"));
    }
    Ok(meta)
}

/// A team's version is MAJOR.MINOR.PATCH, digits only: what Mirador
/// compares and shows.
fn version(file: &str, version: &str) -> Result<(), String> {
    let parts = version.split('.').collect::<Vec<_>>();
    if parts.len() != 3 || !parts.iter().all(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
        return Err(format!("{file}: version `{version}` is not MAJOR.MINOR.PATCH"));
    }
    Ok(())
}

fn license(file: &str, license: &str) -> Result<(), String> {
    if license.trim().is_empty() {
        return Err(format!("{file}: no `license`: a shop names an SPDX license for its teams"));
    }
    Ok(())
}

/// `text` as JSON, refused unread when larger than a bundle may be, and
/// refused when any string in it holds a control character: they are
/// shown to the person, and an escape sequence would draw what it likes.
fn capped(file: &str, text: &str) -> Result<serde_json::Value, String> {
    if text.len() > MAX_TEXT {
        return Err(format!("{file}: larger than {} KB", MAX_TEXT / 1024));
    }
    let value = serde_json::from_str(text).map_err(|e| format!("{file}: {e}"))?;
    match control_char_at(&value, String::new()) {
        Some(field) => Err(format!("{file}: `{field}` holds a control character")),
        None => Ok(value),
    }
}

/// Where in `value` a string holds a control character, as `teams[0].name`.
fn control_char_at(value: &serde_json::Value, at: String) -> Option<String> {
    use serde_json::Value;
    match value {
        Value::String(s) => s.chars().any(char::is_control).then_some(at),
        Value::Array(items) => items.iter().enumerate().find_map(|(i, v)| control_char_at(v, format!("{at}[{i}]"))),
        Value::Object(fields) => fields.iter().find_map(|(k, v)| {
            control_char_at(v, if at.is_empty() { k.clone() } else { format!("{at}.{k}") })
        }),
        _ => None,
    }
}

/// [`capped`], and only in the format version this Mirador reads.
fn versioned(file: &str, key: &str, text: &str) -> Result<serde_json::Value, String> {
    let value = capped(file, text)?;
    match value.get(key).and_then(|v| v.as_u64()) {
        None => Err(format!("{file}: it has no `{key}` version")),
        Some(v) if v != VERSION => {
            Err(format!("{file}: a version {v} shop; this Mirador reads version {VERSION}: update Mirador"))
        }
        Some(_) => Ok(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The forms a shop is shared in, on GitHub, GitLab and Azure DevOps.
    #[test]
    fn a_remote_on_any_host_is_accepted() {
        for url in [
            "https://github.com/SuperHomer/mirador-teams",
            "https://github.com/SuperHomer/mirador-teams.git",
            "https://dev.azure.com/acme/Tools/_git/teams",
            "https://acme@dev.azure.com/acme/Tools/_git/teams",
            "https://git.example.com:8443/teams.git",
            "ssh://git@gitlab.com/group/shop.git",
            "ssh://gitlab.com/group/shop.git",
            "ssh://git@git.example.com:2222/teams.git",
            "git@github.com:SuperHomer/mirador-teams.git",
            "git@ssh.dev.azure.com:v3/acme/Tools/teams",
        ] {
            assert_eq!(check_url(url), Ok(()), "{url}");
        }
    }

    /// Each refusal names the forms that are accepted.
    #[test]
    fn anything_else_is_refused() {
        for url in [
            "",
            "https://github.com/a b",
            "https://github.com/a\tb",
            "https://github.com/a\nb",
            "-uhttps://github.com/x",
            "ext::sh -c touch% /tmp/pwned",
            "ext::sh",
            "fd::3",
            "https::github.com/x",
            "file:///srv/teams.git",
            "http://github.com/x",
            "git://github.com/x",
            "ftp://github.com/x",
            "https://",
            "https:///x",
            "https://github.com",
            "https://github.com/",
            "https://github.com:x/y",
            "https://github.com:/y",
            "https://-oProxyCommand=x/y",
            "https://-u@github.com/y",
            "ssh://-oProxyCommand=x/y",
            "ssh://-l@host/y",
            "ssh://git:secret@host/y",
            "https://user:secret@host/y",
            "ssh://%2DoProxyCommand=x/y",
            "ssh://%2Dl@host/y",
            "-oProxyCommand=x@host:y",
            "git@-oProxyCommand=x:y",
            "-git@host:y",
            "@host:y",
            "git@:y",
            "git@host:",
            "host:path",
            "/srv/teams.git",
            "./teams",
            "../teams",
            "teams",
            "~/teams",
            "C:\\teams",
            "C:/teams",
            "./git@host:x",
        ] {
            let err = check_url(url).expect_err(url);
            assert!(err.contains(ACCEPTED), "{url}: {err}");
        }
    }

    // The official shop's own files, as published.
    const SHOP: &str = r#"{
  "miradorShop": 1,
  "name": "mirador-teams",
  "description": "The official shop of teams for Mirador",
  "maintainer": "SuperHomer",
  "license": "MIT"
}
"#;
    const INDEX: &str = r#"{
  "miradorShopIndex": 1,
  "teams": [
    {
      "name": "omakase-claude",
      "description": "A planner, a worker and a Claude Code reviewer, working the Rails doctrine's way",
      "version": "1.0.0",
      "license": "MIT",
      "path": "teams/omakase-claude",
      "members": [
        {
          "name": "planner",
          "role": "omakase-planner",
          "lead": true
        },
        {
          "name": "worker",
          "role": "omakase-worker",
          "lead": false
        },
        {
          "name": "reviewer",
          "role": "omakase-claude-reviewer",
          "harness": "claude",
          "model": "claude-fable-5-2",
          "lead": false
        }
      ],
      "harnesses": [
        "claude"
      ],
      "models": [
        "claude-fable-5-2"
      ]
    }
  ]
}
"#;
    const TEAM_META: &str = r#"{
  "version": "1.0.0",
  "description": "A planner, a worker and a Claude Code reviewer, working the Rails doctrine's way"
}
"#;

    /// The official shop parses as published, a built-in role's member
    /// with no harness or model.
    #[test]
    fn the_official_shops_files_parse() {
        let shop = parse_shop(SHOP).unwrap();
        assert_eq!((shop.name.as_str(), shop.license.as_str()), ("mirador-teams", "MIT"));
        assert_eq!(shop.maintainer.as_deref(), Some("SuperHomer"));
        let teams = parse_index(INDEX).unwrap();
        assert_eq!(teams.len(), 1);
        let team = &teams[0];
        assert_eq!((team.name.as_str(), team.path.as_str(), team.version.as_str()), ("omakase-claude", "teams/omakase-claude", "1.0.0"));
        let members: Vec<_> = team.members.iter().map(|m| (m.name.as_str(), m.harness.as_deref(), m.model.as_deref(), m.lead)).collect();
        assert_eq!(
            members,
            [("planner", None, None, true), ("worker", None, None, false), ("reviewer", Some("claude"), Some("claude-fable-5-2"), false)]
        );
        assert_eq!((team.harnesses.clone(), team.models.clone()), (vec!["claude".to_string()], vec!["claude-fable-5-2".to_string()]));
        let meta = parse_team_meta(TEAM_META).unwrap();
        assert_eq!((meta.version.as_str(), meta.license, meta.required_skills.len()), ("1.0.0", None, 0));
    }

    /// A later minor addition does not break an older Mirador.
    #[test]
    fn an_unknown_field_is_ignored() {
        let with = |text: &str, key: &str| text.replacen('{', &format!("{{ \"{key}\": [1], "), 1);
        assert_eq!(parse_shop(&with(SHOP, "website")), parse_shop(SHOP));
        assert_eq!(parse_index(&with(INDEX, "generatedBy")), parse_index(INDEX));
        assert_eq!(parse_team_meta(&with(TEAM_META, "homepage")), parse_team_meta(TEAM_META));
    }

    /// Another format version, a missing one, and an oversized file are
    /// refused, each naming its file.
    #[test]
    fn only_version_1_is_read() {
        let v2 = parse_shop(&SHOP.replace("\"miradorShop\": 1", "\"miradorShop\": 2")).unwrap_err();
        assert!(v2.starts_with("shop.json: ") && v2.contains("update Mirador"), "{v2}");
        let v2 = parse_index(&INDEX.replace("\"miradorShopIndex\": 1", "\"miradorShopIndex\": 2")).unwrap_err();
        assert!(v2.starts_with("index.json: ") && v2.contains("update Mirador"), "{v2}");
        let none = parse_shop(r#"{ "name": "s", "description": "d", "license": "MIT" }"#).unwrap_err();
        assert!(none.contains("no `miradorShop`"), "{none}");
        let big = format!("{SHOP}{}", " ".repeat(MAX_TEXT));
        assert!(parse_shop(&big).unwrap_err().contains("larger than"));
    }

    #[test]
    fn a_shop_names_a_license_and_a_plain_name() {
        let no_license = SHOP.replace(",\n  \"license\": \"MIT\"", "");
        assert!(parse_shop(&no_license).unwrap_err().starts_with("shop.json: "), "missing license");
        let blank = SHOP.replace("\"license\": \"MIT\"", "\"license\": \" \"");
        assert!(parse_shop(&blank).unwrap_err().contains("no `license`"), "blank license");
        let bad_name = SHOP.replace("\"name\": \"mirador-teams\"", "\"name\": \"../x\"");
        assert!(parse_shop(&bad_name).unwrap_err().contains("not a shop name"), "bad name");
        let blank = INDEX.replace("\"license\": \"MIT\"", "\"license\": \"\"");
        assert!(parse_index(&blank).unwrap_err().starts_with("index.json: no `license`"), "blank index license");
        let blank = TEAM_META.replacen('{', "{ \"license\": \" \",", 1);
        assert!(parse_team_meta(&blank).unwrap_err().starts_with("team.json: no `license`"), "blank team license");
    }

    /// No string a shop gives can hold a newline or an escape sequence.
    #[test]
    fn a_control_character_is_refused_anywhere() {
        let err = parse_shop(&SHOP.replace("The official", "The\\u001b[2Jofficial")).unwrap_err();
        assert_eq!(err, "shop.json: `description` holds a control character");
        let err = parse_index(&INDEX.replace("\"name\": \"reviewer\"", "\"name\": \"rev\\niewer\"")).unwrap_err();
        assert_eq!(err, "index.json: `teams[0].members[2].name` holds a control character");
        let err = parse_team_meta(&TEAM_META.replace("A planner", "A\\tplanner")).unwrap_err();
        assert_eq!(err, "team.json: `description` holds a control character");
    }

    /// A team is at `teams/<name>`, under a plain name, listed once.
    #[test]
    fn an_index_lists_each_team_once_at_its_folder() {
        let moved = INDEX.replace("\"path\": \"teams/omakase-claude\"", "\"path\": \"teams/other\"");
        assert!(parse_index(&moved).unwrap_err().contains("not `teams/omakase-claude`"), "bad path");
        let escaped = INDEX.replace("teams/omakase-claude", "teams/../x").replace("\"name\": \"omakase-claude\"", "\"name\": \"../x\"");
        assert!(parse_index(&escaped).unwrap_err().contains("not a team name"), "bad name");
        let team = &INDEX[INDEX.find("    {").unwrap()..INDEX.rfind("  ]").unwrap()];
        let twice = INDEX.replacen(team, &format!("{},\n{team}", team.trim_end()), 1);
        assert_eq!(parse_index(&twice).unwrap_err(), "index.json: team `omakase-claude` is listed twice");
        let v = INDEX.replace("\"version\": \"1.0.0\"", "\"version\": \"1.0\"");
        assert_eq!(parse_index(&v).unwrap_err(), "index.json: version `1.0` is not MAJOR.MINOR.PATCH");
        for (from, to) in [("\"name\": \"worker\"", "\"name\": \"-w\""), ("\"role\": \"omakase-worker\"", "\"role\": \"../w\"")] {
            let err = parse_index(&INDEX.replace(from, to)).unwrap_err();
            assert!(err.contains("not plain names"), "{to}: {err}");
        }
    }

    #[test]
    fn a_team_version_is_major_minor_patch() {
        for bad in ["1.0", "1.0.0.0", "v1.0.0", "1.0.0-beta", "1..0", ""] {
            let text = TEAM_META.replace("1.0.0", bad);
            let err = parse_team_meta(&text).unwrap_err();
            assert!(err.starts_with("team.json: version"), "{bad}: {err}");
        }
        assert_eq!(parse_team_meta(&TEAM_META.replace("1.0.0", "10.20.300")).unwrap().version, "10.20.300");
        let skills = TEAM_META.replacen('{', "{ \"requiredSkills\": [\"pdf\", \"../x\"],", 1);
        assert_eq!(parse_team_meta(&skills).unwrap_err(), "team.json: `../x` in `requiredSkills` is not a skill name");
        let skills = TEAM_META.replacen('{', "{ \"requiredSkills\": [\"pdf\"],", 1);
        assert_eq!(parse_team_meta(&skills).unwrap().required_skills, ["pdf"]);
    }
}
