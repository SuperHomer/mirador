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

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use cmux_protocol::{AgentRole, BrowsedShop, CatalogKind, RoleSource, Shop, ShopInfo, ShopMember, ShopTeam, TeamImportPlan};
use serde::{Deserialize, Serialize};

use crate::role_files::{Kind, Places};
use crate::roles::is_name;
use crate::team_bundle::{Bundle, SkillFile, MAX_TEXT};

/// The official shop, always listed first.
pub const OFFICIAL_NAME: &str = "mirador-teams";
pub const OFFICIAL_URL: &str = "https://github.com/SuperHomer/mirador-teams";

/// The shop listed as `name` is the official one. The name decides:
/// `config::shops_in` lists the official shop first and drops a saved
/// one under its name, so no other URL is ever listed as it.
pub fn is_official(name: &str) -> bool {
    name == OFFICIAL_NAME
}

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
    // A plugin's skill is `plugin:skill`: the person has that plugin, or
    // the team cannot start; Mirador never sets one up.
    let skill_name = |s: &str| is_name(s) || s.split_once(':').is_some_and(|(plugin, skill)| is_name(plugin) && is_name(skill));
    if let Some(skill) = meta.required_skills.iter().find(|s| !skill_name(s)) {
        return Err(format!("team.json: `{skill}` in `requiredSkills` is neither a skill name nor `plugin:skill`"));
    }
    Ok(meta)
}

pub use cmux_protocol::{Flow, FlowActor, FlowEdge, FlowPhase, FlowSubagent};

/// A team folder's `flow.json`, checked against the team's `members`
/// (as [`crate::teams::seats`] names them): every name in it is a member
/// or one of its actors, and every edge is drawn in exactly one phase.
pub fn parse_flow(text: &str, members: &[String]) -> Result<Flow, String> {
    let value = versioned("flow.json", "miradorFlow", text)?;
    let flow: Flow = serde_json::from_value(value).map_err(|e| format!("flow.json: {e}"))?;
    let refuse = |why: String| Err(format!("flow.json: {why}"));
    let blank = |s: &str| s.trim().is_empty();
    let is_member = |name: &str| members.iter().any(|m| m == name);
    let mut actors = BTreeSet::new();
    for (i, actor) in flow.actors.iter().enumerate() {
        if blank(&actor.id) || blank(&actor.label) {
            return refuse(format!("`actors[{i}]` has an empty `id` or `label`"));
        }
        if is_member(&actor.id) {
            return refuse(format!("`actors[{i}].id` is `{}`, a member's name", actor.id));
        }
        if !actors.insert(actor.id.as_str()) {
            return refuse(format!("`actors[{i}].id` `{}` is used twice", actor.id));
        }
    }
    let mut edges = BTreeMap::new();
    for (i, edge) in flow.edges.iter().enumerate() {
        if blank(&edge.id) || blank(&edge.label) {
            return refuse(format!("`edges[{i}]` has an empty `id` or `label`"));
        }
        for (field, end) in [("from", &edge.from), ("to", &edge.to)] {
            if !is_member(end) && !actors.contains(end.as_str()) {
                return refuse(format!("`edges[{i}].{field}` is `{end}`, neither a member nor an actor"));
            }
        }
        if edges.insert(edge.id.as_str(), None::<&str>).is_some() {
            return refuse(format!("`edges[{i}].id` `{}` is used twice", edge.id));
        }
    }
    for (i, phase) in flow.phases.iter().enumerate() {
        if blank(&phase.name) {
            return refuse(format!("`phases[{i}].name` is empty"));
        }
        if phase.edges.is_empty() {
            return refuse(format!("`phases[{i}].edges` is empty: a phase draws at least one edge"));
        }
        if phase.repeat.as_deref().is_some_and(blank) {
            return refuse(format!("`phases[{i}].loop` is empty: leave it out for a phase that does not repeat"));
        }
        for id in &phase.edges {
            match edges.get_mut(id.as_str()) {
                None => return refuse(format!("`phases[{i}].edges` names `{id}`, which is no edge")),
                Some(Some(first)) => {
                    return refuse(format!("edge `{id}` is in phase `{first}` and again in `{}`", phase.name));
                }
                Some(in_phase) => *in_phase = Some(phase.name.as_str()),
            }
        }
    }
    if let Some(edge) = flow.edges.iter().find(|e| edges[e.id.as_str()].is_none()) {
        return refuse(format!("edge `{}` is in no phase", edge.id));
    }
    for (i, subagent) in flow.subagents.iter().enumerate() {
        if !is_member(&subagent.member) {
            return refuse(format!("`subagents[{i}].member` is `{}`, not a member", subagent.member));
        }
        if blank(&subagent.description) {
            return refuse(format!("`subagents[{i}].description` is empty"));
        }
    }
    Ok(flow)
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
            Err(format!("{file}: format version {v}; this Mirador reads version {VERSION}: update Mirador"))
        }
        Some(_) => Ok(value),
    }
}

/// The most a shop's files may weigh once fetched, history aside. It is
/// checked after the download: git has no client-side limit on what a
/// server sends, so this is not a limit on the transfer.
pub const MAX_SHOP_BYTES: u64 = 20 * 1024 * 1024;

/// The most one team's skills may weigh in all. Well under
/// [`MAX_SHOP_BYTES`]: every fetch of the shop downloads every team's
/// skills, so one team allowed the shop's whole cap would make the next
/// change anywhere in the shop push it over, and every fetch of it,
/// for every team in it, would fail.
pub const MAX_TEAM_SKILLS_BYTES: u64 = 5 * 1024 * 1024;

/// What is wrong with a shop whose files, `.git` aside, weigh `bytes`:
/// over [`MAX_SHOP_BYTES`], every fetch of it is refused.
fn shop_size_problem(bytes: u64) -> Option<String> {
    (bytes > MAX_SHOP_BYTES).then(|| {
        format!("the shop's files are larger than {} MB in all: a fetch of it would be refused", MAX_SHOP_BYTES / 1024 / 1024)
    })
}

/// A shop as fetched: its files in the app's cache, at a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub dir: PathBuf,
    pub commit: String,
}

impl Fetched {
    /// Refuses when this fetch is not at `read`, the commit the person
    /// read the team at: what is installed is what was read. None, as
    /// `mira team install` gives, takes whatever was fetched.
    pub fn at(&self, read: Option<&str>) -> Result<(), String> {
        match read {
            Some(read) if read != self.commit => Err(format!(
                "the shop changed since you read it (now at {}, read at {}): read it again",
                short(&self.commit),
                short(read)
            )),
            _ => Ok(()),
        }
    }
}

fn short(commit: &str) -> &str {
    &commit[..commit.len().min(7)]
}

/// Fetches the shop at `url` into the app's cache, replacing what an
/// earlier fetch left there, and answers what `read` makes of it. The
/// cache is held until `read` is done, so what it reads is the commit
/// fetched, not one another fetch of the same shop put there since.
pub fn fetched<T>(url: &str, read: impl FnOnce(&Fetched) -> Result<T, String>) -> Result<T, String> {
    check_url(url)?;
    fetched_in(url, &cache_dir(), MAX_SHOP_BYTES, read)
}

/// One lock per cache key: two fetches or removals of one shop would race
/// on its temporary folder and `<key>`, but shops apart never touch each other.
/// Not one lock for all, since a slow host would then hold up every
/// shop: git has no connect timeout for https, and curl's default is
/// about five minutes. The map keeps a lock for each shop fetched since
/// launch, a few bytes each.
static LOCKS: Mutex<BTreeMap<String, Arc<Mutex<()>>>> = Mutex::new(BTreeMap::new());

fn key_lock(key: &str) -> Arc<Mutex<()>> {
    let mut locks = LOCKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    locks.entry(key.to_string()).or_default().clone()
}

fn held(lock: &Mutex<()>) -> MutexGuard<'_, ()> {
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn fetched_in<T>(url: &str, cache: &Path, max_bytes: u64, read: impl FnOnce(&Fetched) -> Result<T, String>) -> Result<T, String> {
    let lock = key_lock(&cache_key(url));
    let _held = held(&lock);
    read(&fetch_into(url, cache, max_bytes)?)
}

fn cache_dir() -> PathBuf {
    crate::session::data_dir().join("shops")
}

/// A shop's directory in the cache, named for its URL. FNV-1a, since
/// std's hasher may change between Rust releases and move every cache.
fn cache_key(url: &str) -> String {
    let hash = url.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

/// The teams of `shop`, a listed one, fetched now: its `shop.json` and
/// `index.json` read, nothing else of it, and each member on a built-in
/// role given this Mirador's harness and model for it.
pub fn browse(shop: &Shop) -> Result<BrowsedShop, String> {
    check_url(&shop.url)?;
    browse_in(shop, &cache_dir())
}

fn browse_in(shop: &Shop, cache: &Path) -> Result<BrowsedShop, String> {
    let (commit, mut teams) = fetched_in(&shop.url, cache, MAX_SHOP_BYTES, |fetched| {
        parse_shop(&read_capped(&fetched.dir, "shop.json")?)?;
        Ok((fetched.commit.clone(), parse_index(&read_capped(&fetched.dir, "index.json")?)?))
    })?;
    let builtins: Vec<AgentRole> = crate::builtin::of("roles")
        .filter_map(|(_, name, text)| crate::roles::parse_role(&name, text).ok().map(|(role, _)| role))
        .collect();
    with_builtin_roles(&mut teams, &builtins);
    Ok(BrowsedShop {
        name: shop.name.clone(),
        url: shop.url.clone(),
        official: is_official(&shop.name),
        commit: Some(commit), teams,
        error: None,
    })
}

/// An index has no harness or model for a member on a built-in role, so
/// that it depends on the shop alone: the reader fills them from its own
/// `builtins`. A member with a harness, or on a role that is not one of
/// them, is left as the index has it.
pub(crate) fn with_builtin_roles(teams: &mut [ShopTeam], builtins: &[AgentRole]) {
    for member in teams.iter_mut().flat_map(|t| t.members.iter_mut()) {
        if member.harness.is_some() {
            continue;
        }
        if let Some(role) = builtins.iter().find(|r| r.name == member.role) {
            member.harness = Some(crate::agents::program_of(role.harness).into());
            member.model = role.model.clone();
        }
    }
}

/// One team of a fetched shop, read from its own folder and checked
/// against the index: what an install shows and writes.
#[derive(Debug, Clone)]
pub struct ShopTeamFiles {
    pub bundle: Bundle,
    pub meta: TeamMeta,
    /// The index's entry, which the folder was found to agree with.
    pub entry: ShopTeam,
    /// Every file of its `skills/` folder.
    pub skills: Vec<SkillFile>,
}

/// The team `team` of the shop fetched into `dir`: listed in its index,
/// with a folder holding every mandatory file, a bundle of that team, and
/// an index entry that says exactly what the folder does. The folder's
/// files are what is installed, never the index's description of them.
pub fn team_in(dir: &Path, team: &str) -> Result<ShopTeamFiles, String> {
    let shop = parse_shop(&read_capped(dir, "shop.json")?)?;
    let teams = parse_index(&read_capped(dir, "index.json")?)?;
    let Some(entry) = teams.iter().find(|t| t.name == team).cloned() else {
        let names: Vec<&str> = teams.iter().map(|t| t.name.as_str()).collect();
        return Err(format!("the shop has no team `{team}`: its index lists {}", names.join(", ")));
    };
    let folder = &entry.path;
    if !std::fs::symlink_metadata(dir.join(folder)).is_ok_and(|m| m.is_dir()) {
        return Err(format!("{folder}: the index lists team `{team}`, but the shop has no such folder"));
    }
    let (bundle, meta, derived) = read_folder(dir, folder, team, &shop.license).map_err(|problems| problems.join("\n"))?;
    let skills = skill_files(dir, folder).map_err(|problems| problems.join("\n"))?;
    let as_json = |t: &ShopTeam| serde_json::to_value(t).map_err(|e| e.to_string());
    if let Some(field) = first_difference(&as_json(&derived)?, &as_json(&entry)?, String::new()) {
        return Err(format!("index.json: team `{team}`'s `{field}` is not what its folder says: the index is out of date"));
    }
    Ok(ShopTeamFiles { bundle, meta, entry, skills })
}

/// Every file of the skills in `folder/skills` of the shop at `dir`, a
/// skill a folder with a SKILL.md, in name order. Hidden files (`.`),
/// which Finder and editors leave, are not part of a skill. Refused:
/// anything but a folder or a file, a link most of all, since an install
/// would copy what it points at; a name that is not one, which a plugin's
/// `plugin:skill` never is, since a shop never ships a plugin's skill; a
/// file over [`MAX_TEXT`], and skills over [`MAX_TEAM_SKILLS_BYTES`] in all.
pub(crate) fn skill_files(dir: &Path, folder: &str) -> Result<Vec<SkillFile>, Vec<String>> {
    let skills = format!("{folder}/skills");
    if std::fs::symlink_metadata(dir.join(&skills)).is_err() {
        return Ok(Vec::new());
    }
    let mut problems = Vec::new();
    let mut files = Vec::new();
    let mut total = 0;
    if let Err(e) = real(dir, &skills, true) {
        return Err(vec![e]);
    }
    for skill in sorted_names(dir, &skills, &mut problems) {
        let at = format!("{skills}/{skill}");
        if !is_name(&skill) {
            problems.push(format!("{at}: not a skill name; a plugin's skill is only required, in team.json's `requiredSkills`"));
            continue;
        }
        if let Err(e) = real(dir, &at, true) {
            problems.push(e);
            continue;
        }
        total += walk_skill(dir, &at, &skill, &[], &mut files, &mut problems);
    }
    if total > MAX_TEAM_SKILLS_BYTES {
        problems.push(format!("{skills}: larger than {} MB in all", MAX_TEAM_SKILLS_BYTES / 1024 / 1024));
    }
    files.sort_by(|a, b| (&a.skill, &a.file).cmp(&(&b.skill, &b.file)));
    if problems.is_empty() {
        Ok(files)
    } else {
        Err(problems)
    }
}

/// Every file of skill `skill`, the folder `at` in `dir`, into `files`,
/// as [`skill_files`] takes them, and what is wrong into `problems`:
/// their bytes in all. `at` itself is read as it is, a link or not.
/// Folders named in `leave_out` are not read.
fn walk_skill(
    dir: &Path,
    at: &str,
    skill: &str,
    leave_out: &[&str],
    files: &mut Vec<SkillFile>,
    problems: &mut Vec<String>,
) -> u64 {
    let mut total = 0;
    if !std::fs::symlink_metadata(dir.join(at).join("SKILL.md")).is_ok_and(|m| m.is_file()) {
        problems.push(format!("{at}: no SKILL.md in it"));
    }
    let mut pending = vec![String::new()];
    while let Some(sub) = pending.pop() {
        let here = if sub.is_empty() { at.to_string() } else { format!("{at}/{sub}") };
        for name in sorted_names(dir, &here, problems) {
            let path = format!("{here}/{name}");
            let file = if sub.is_empty() { name.clone() } else { format!("{sub}/{name}") };
            let Ok(meta) = std::fs::symlink_metadata(dir.join(&path)) else { continue };
            if !is_name(&name) {
                problems.push(format!("{path}: a name is letters, digits, `-`, `_` and `.`"));
            } else if meta.file_type().is_symlink() {
                problems.push(format!("{path}: a link, which a skill cannot carry"));
            } else if meta.is_dir() {
                if !leave_out.contains(&name.as_str()) {
                    pending.push(file);
                }
            } else if !meta.is_file() {
                problems.push(format!("{path}: not a file"));
            } else if meta.len() > MAX_TEXT as u64 {
                problems.push(format!("{path}: larger than {} KB", MAX_TEXT / 1024));
            } else {
                total += meta.len();
                match std::fs::read(dir.join(&path)) {
                    Ok(bytes) => files.push(SkillFile { skill: skill.into(), file, bytes }),
                    Err(e) => problems.push(format!("{path}: {e}")),
                }
            }
        }
    }
    total
}

/// The names in the folder `path` of the shop at `dir`, sorted, hidden
/// ones left out.
fn sorted_names(dir: &Path, path: &str, problems: &mut Vec<String>) -> Vec<String> {
    let entries = match std::fs::read_dir(dir.join(path)) {
        Ok(entries) => entries,
        Err(e) => {
            problems.push(format!("{path}: {e}"));
            return Vec::new();
        }
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        match entry.file_name().into_string() {
            Ok(name) if name.starts_with('.') => {}
            Ok(name) => names.push(name),
            Err(name) => problems.push(format!("{path}/{}: not a name", name.to_string_lossy())),
        }
    }
    names.sort();
    names
}

/// The team folder `folder` (`teams/<team>`) of the shop at `dir`, read
/// as both an install and `mira shop check` read it: every mandatory
/// file there and under the cap, a bundle of team `team`, its team.json,
/// its index entry as derived, and its flow.json against the members.
/// Every problem found, when there is one; a check that needs a file
/// another problem left unread is not made.
fn read_folder(dir: &Path, folder: &str, team: &str, shop_license: &str) -> Result<(Bundle, TeamMeta, ShopTeam), Vec<String>> {
    let mut problems = Vec::new();
    // README.md is only read, for the cap: it is shown as text.
    if let Err(e) = read_capped(dir, &format!("{folder}/README.md")) {
        problems.push(e);
    }
    let read = |file: &str| read_capped(dir, &format!("{folder}/{file}"));
    let texts = Texts { bundle: read(&format!("{team}.mirador-team.json")), meta: read("team.json"), flow: read("flow.json") };
    match folder_of(folder, team, shop_license, texts) {
        Ok(read) if problems.is_empty() => Ok(read),
        Ok(_) => Err(problems),
        Err(found) => Err(problems.into_iter().chain(found).collect()),
    }
}

/// A team folder's files, as read or as about to be written.
struct Texts {
    bundle: Result<String, String>,
    meta: Result<String, String>,
    flow: Result<String, String>,
}

/// What [`read_folder`] makes of the files of `folder`, from their texts.
fn folder_of(folder: &str, team: &str, shop_license: &str, texts: Texts) -> Result<(Bundle, TeamMeta, ShopTeam), Vec<String>> {
    let mut problems = Vec::new();
    let bundle_file = format!("{folder}/{team}.mirador-team.json");
    let bundle = texts.bundle.and_then(|text| {
        let bundle = crate::team_bundle::parse(&text).map_err(|e| format!("{bundle_file}: {e}"))?;
        match bundle.team == team {
            true => Ok(bundle),
            false => Err(format!("{bundle_file}: the bundle is team `{}`, not `{team}`", bundle.team)),
        }
    });
    let meta = texts.meta.and_then(|text| parse_team_meta(&text).map_err(|e| format!("{folder}/{e}")));
    let flow = texts.flow;
    let derived = match (&bundle, &meta) {
        (Ok(bundle), Ok(meta)) => Some(index_entry(bundle, meta, shop_license).map_err(|e| format!("{bundle_file}: {e}"))),
        _ => None,
    };
    problems.extend([bundle.as_ref().err(), meta.as_ref().err(), flow.as_ref().err()].into_iter().flatten().cloned());
    problems.extend(derived.as_ref().and_then(|d| d.as_ref().err()).cloned());
    if let (Ok(text), Some(Ok(entry))) = (&flow, &derived) {
        let members: Vec<String> = entry.members.iter().map(|m| m.name.clone()).collect();
        if let Err(e) = parse_flow(text, &members) {
            problems.push(format!("{folder}/{e}"));
        }
    }
    match (bundle, meta, derived) {
        (Ok(bundle), Ok(meta), Some(Ok(entry))) if problems.is_empty() => Ok((bundle, meta, entry)),
        _ => Err(problems),
    }
}

/// What `mira shop check` found in a shop's working copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShopCheck {
    /// The shop's name, when its shop.json parses.
    pub name: Option<String>,
    /// Team folders under `teams/`.
    pub teams: usize,
    /// Every problem but the index's, each on its own.
    pub problems: Vec<String>,
    /// The index.json its team folders give, when every one of them does.
    pub index: Option<String>,
    /// index.json on disk is not `index`.
    pub index_stale: bool,
}

/// Paths of one person's computer, which a role shared in a shop must
/// not carry: a home, or inside an app bundle. A home is matched where a
/// path can start, so `/home/` in a URL's path is not one.
const MACHINE_PATHS: &[&str] = &["/Users/", "/home/", "C:\\Users\\", "C:/Users/", ".app/Contents/"];

/// Checks the shop whose working copy is at `dir` by the format, as its
/// maintainer or its CI runs it: every problem, not the first. With
/// `write`, a stale or missing index.json is written when it is the only
/// problem; any other leaves it as it is. With `base`, a git ref (a pull
/// request's base branch), a team changed since it must have raised its
/// version.
pub fn check_shop(dir: &Path, write: bool, base: Option<&str>) -> ShopCheck {
    let mut problems = Vec::new();
    let base = base.and_then(|name| match base_commit(dir, name) {
        Ok(commit) => Some((name, commit)),
        Err(e) => {
            problems.push(e);
            None
        }
    });
    let shop = read_capped(dir, "shop.json").and_then(|text| parse_shop(&text));
    let name = shop.as_ref().ok().map(|s| s.name.clone());
    let license = shop.as_ref().map(|s| s.license.clone()).unwrap_or_default();
    if let Err(e) = shop {
        problems.push(e);
    }
    let mut folders = Vec::new();
    match std::fs::read_dir(dir.join("teams")) {
        Err(e) => problems.push(format!("teams: {e}")),
        Ok(entries) => {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                // A dot-entry is the computer's, not the shop's: a
                // Finder `.DS_Store`, which git ignores too.
                if name.starts_with('.') {
                    continue;
                }
                match entry.file_type().is_ok_and(|t| t.is_dir()) && is_name(&name) {
                    true => folders.push(name),
                    false => problems.push(format!("teams/{name}: not a team folder")),
                }
            }
        }
    }
    folders.sort();
    match tree_bytes(dir, true) {
        Ok(bytes) => problems.extend(shop_size_problem(bytes)),
        Err(e) => problems.push(format!("could not read the shop: {e}")),
    }
    let mut entries = Vec::new();
    for team in &folders {
        let folder = format!("teams/{team}");
        match read_folder(dir, &folder, team, &license) {
            Err(found) => problems.extend(found),
            Ok((bundle, meta, entry)) => {
                let skills = skill_files(dir, &folder).unwrap_or_else(|found| {
                    problems.extend(found);
                    Vec::new()
                });
                problems.extend(bundle_problems(dir, &folder, &bundle, &meta, &skills));
                if let Some((name, commit)) = &base {
                    problems.extend(version_problem(dir, &folder, name, commit, &meta.version).err());
                }
                entries.push(entry);
            }
        }
    }
    let mut check = ShopCheck { name, teams: folders.len(), problems, index: None, index_stale: false };
    if check.name.is_none() || entries.len() != folders.len() {
        return check;
    }
    let index = index_text(&entries);
    // As committed, not as checked out: Git on Windows writes the file
    // with CRLF (core.autocrlf), and --write's LF would be no change to it.
    let on_disk = std::fs::read_to_string(dir.join("index.json")).ok().map(|text| text.replace("\r\n", "\n"));
    check.index_stale = on_disk.as_ref() != Some(&index);
    if write && check.index_stale && check.problems.is_empty() {
        match real(dir, "index.json", false).and_then(|()| std::fs::write(dir.join("index.json"), &index).map_err(|e| format!("index.json: {e}"))) {
            Ok(()) => check.index_stale = false,
            Err(e) => check.problems.push(e),
        }
    }
    check.index = Some(index);
    check
}

/// index.json for `teams`, as the format writes it: what `shop check`
/// compares to the byte.
fn index_text(teams: &[ShopTeam]) -> String {
    let index = serde_json::json!({ "miradorShopIndex": VERSION, "teams": teams });
    serde_json::to_string_pretty(&index).expect("an index serializes") + "\n"
}

/// What `mira shop new` writes, beside shop.json and index.json.
const TEMPLATE: &[(&str, &str)] = &[
    ("teams/.gitkeep", ""),
    (".gitignore", include_str!("shop_template/gitignore")),
    ("README.md", include_str!("shop_template/README.md")),
    (".github/workflows/check.yml", include_str!("shop_template/check.yml")),
];

/// What a new shop's shop.json says; `None` takes the default.
#[derive(Debug, Clone, Default)]
pub struct NewShop<'a> {
    /// The folder's name by default.
    pub name: Option<&'a str>,
    pub description: Option<&'a str>,
    /// MIT by default.
    pub license: Option<&'a str>,
    pub maintainer: Option<&'a str>,
}

/// Writes a new shop with no team into `dir`, which may not exist yet
/// but holds nothing if it does: its shop.json and index.json, an empty
/// teams/, a README, and a CI workflow that runs `mira shop check` on
/// each push and pull request. Answers its shop.json and the files
/// written. Nothing is written when anything is refused.
pub fn new_shop(dir: &Path, new: &NewShop) -> Result<(ShopInfo, Vec<&'static str>), String> {
    if let Ok(meta) = std::fs::symlink_metadata(dir) {
        let empty = meta.is_dir() && std::fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_none());
        if !empty {
            return Err(format!("{} is already there and not an empty folder", dir.display()));
        }
    }
    let folder = std::path::absolute(dir).ok().and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()));
    let Some(name) = new.name.map(String::from).or(folder) else {
        return Err("a shop needs a name: --name".into());
    };
    let mut shop = serde_json::json!({
        "miradorShop": VERSION,
        "name": name,
        "description": new.description.unwrap_or("Teams for Mirador"),
    });
    if let Some(maintainer) = new.maintainer {
        shop["maintainer"] = maintainer.into();
    }
    shop["license"] = new.license.unwrap_or("MIT").into();
    let shop_text = serde_json::to_string_pretty(&shop).expect("a shop serializes") + "\n";
    let info = parse_shop(&shop_text).map_err(|e| match is_name(&name) {
        true => e,
        false => format!("{e}: give it one with --name (letters, digits, `-`, `_` and `.`)"),
    })?;
    let readme = |text: &str| text.replace("{name}", &info.name).replace("{description}", &info.description);
    let index = index_text(&[]);
    let files = [("shop.json", shop_text), ("index.json", index)]
        .into_iter()
        .chain(TEMPLATE.iter().map(|&(file, text)| (file, if file == "README.md" { readme(text) } else { text.into() })));
    let mut written = Vec::new();
    for (file, text) in files {
        let path = dir.join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("could not create {}: {e}", parent.display()))?;
        }
        std::fs::write(&path, text).map_err(|e| format!("could not write {}: {e}", path.display()))?;
        written.push(file);
    }
    Ok((info, written))
}

/// Which part of a team's version an update raises.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Bump {
    Major,
    Minor,
    #[default]
    Patch,
}

/// What `mira team publish` did to a shop's working copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    /// `teams/<team>`.
    pub folder: String,
    /// The version it had; `None` for a team new to the shop.
    pub old_version: Option<String>,
    pub version: String,
    /// Paths in the shop, in the order written.
    pub written: Vec<String>,
    /// Skill files no longer shipped, removed.
    pub removed: Vec<String>,
}

/// The skills a published team's roles name, as `mira team publish`
/// found them: the files to ship, where each skill came from, and what
/// the team requires instead of shipping.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShippedSkills {
    pub files: Vec<SkillFile>,
    /// Each skill shipped and the folder it was read from.
    pub from: Vec<(String, PathBuf)>,
    /// A plugin's (`plugin:skill`), and Mirador's own: every Mirador
    /// has those.
    pub required: Vec<String>,
    /// The folders of the skills shipped from elsewhere than the
    /// installed team's own copy: the person's own, never read for a
    /// shop before, so read in the clone before they are pushed.
    pub outside: Vec<PathBuf>,
}

/// Where `mira team publish` looks for a skill a role names, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillSources {
    /// The installed team's folder, `<teams dir>/<team>`, whose
    /// `skills/` a shop's install wrote.
    pub team: Option<PathBuf>,
    /// The repository root of where publish runs, else that folder: its
    /// `.claude/skills/`.
    pub project: Option<PathBuf>,
    /// Each Claude Code account's directory: its `skills/`.
    pub accounts: Vec<PathBuf>,
}

impl SkillSources {
    /// Where team `team` of `catalog` finds its skills from `cwd`.
    pub fn here(catalog: &cmux_protocol::RoleCatalog, team: &str, cwd: &Path) -> Self {
        let team = catalog
            .teams
            .iter()
            .find(|t| t.name == team)
            .filter(|t| t.source != RoleSource::Builtin && Path::new(&t.path).is_absolute())
            .and_then(|t| Some(Path::new(&t.path).parent()?.join(&t.name)));
        let project = cwd.to_str().and_then(crate::git::find_repo_root).unwrap_or_else(|| cwd.to_path_buf());
        SkillSources { team, project: Some(project), accounts: crate::claude_integration::accounts() }
    }

    fn places(&self, skill: &str) -> Vec<PathBuf> {
        let team = self.team.iter().map(|t| t.join("skills").join(skill));
        let project = self.project.iter().map(|p| p.join(".claude").join("skills").join(skill));
        let accounts = self.accounts.iter().map(|a| a.join("skills").join(skill));
        team.chain(project).chain(accounts).collect()
    }
}

/// What a script's run leaves in a skill one keeps by hand, never part
/// of it: left out of what is published.
const BUILT: &[&str] = &["__pycache__", "node_modules"];

/// The skills `bundle`'s roles name: a plugin's and Mirador's own
/// required, each other read from the first of `sources` that has it. A
/// person's own files, so a skill folder may be a link (people link
/// skills in); inside it, as a shop's: regular files with plain names,
/// none hidden, each and all within the shop's caps, and a SKILL.md.
/// Refused when a skill is nowhere, with where it was looked for.
pub fn skills_to_publish(bundle: &Bundle, sources: &SkillSources) -> Result<ShippedSkills, String> {
    let mut named = BTreeSet::new();
    for file in bundle.files.iter().filter(|f| f.kind == Kind::Role) {
        if let Ok((role, _)) = crate::roles::parse_role(&file.name, &file.text) {
            named.extend(role.skills.unwrap_or_default());
        }
    }
    let mut shipped = ShippedSkills::default();
    let mut problems = Vec::new();
    let mut total = 0;
    for skill in named {
        let plugins = skill.split_once(':').is_some_and(|(plugin, name)| is_name(plugin) && is_name(name));
        if plugins || crate::claude_integration::mirador_skill(&skill) {
            shipped.required.push(skill);
            continue;
        }
        if !is_name(&skill) {
            problems.push(format!("a role names `{skill}`, which is neither a skill name nor `plugin:skill`"));
            continue;
        }
        let places = sources.places(&skill);
        let Some(found) = places.iter().find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_dir())) else {
            let looked: Vec<String> = places.iter().map(|p| p.display().to_string()).collect();
            problems.push(format!(
                "skill `{skill}` is in none of {}: if a plugin brings it, name it `<plugin>:{skill}` in the role",
                looked.join(", ")
            ));
            continue;
        };
        total += walk_skill(Path::new(""), &found.to_string_lossy(), &skill, BUILT, &mut shipped.files, &mut problems);
        if !sources.team.as_ref().is_some_and(|team| found.starts_with(team)) {
            shipped.outside.push(found.clone());
        }
        shipped.from.push((skill, found.clone()));
    }
    if total > MAX_TEAM_SKILLS_BYTES {
        problems.push(format!("the skills are larger than {} MB in all", MAX_TEAM_SKILLS_BYTES / 1024 / 1024));
    }
    shipped.files.sort_by(|a, b| (&a.skill, &a.file).cmp(&(&b.skill, &b.file)));
    match problems.is_empty() {
        true => Ok(shipped),
        false => Err(problems.join("\n")),
    }
}

/// Writes `bundle`, as `team export` gives it, into the shop whose
/// working copy is at `dir`. A team new to the shop gets version 1.0.0,
/// `description` (which it needs), a flow from the person to its lead
/// and from the lead to each other member, and a README from its
/// members; one already there gets the bundle and its version raised by
/// `bump`, and keeps its README and flow. Its `skills/` becomes exactly
/// `skills.files`, and team.json's `requiredSkills` takes in
/// `skills.required`. The team is checked as `shop
/// check` checks it before anything is written, and refused with every
/// problem; then the index is written as `shop check --write` writes it.
/// Nothing touches git.
pub fn publish_team(
    dir: &Path,
    bundle: &Bundle,
    skills: &ShippedSkills,
    bump: Bump,
    description: Option<&str>,
) -> Result<Published, String> {
    let shop = parse_shop(&read_capped(dir, "shop.json")?)?;
    if !is_name(&bundle.team) {
        return Err(format!("`{}` is not a team name", bundle.team));
    }
    let folder = format!("teams/{}", bundle.team);
    // A cloned shop can carry a link where a file is written, and writing
    // through it would change whatever it points at.
    let bundle_file = format!("{folder}/{}.mirador-team.json", bundle.team);
    let meta_file = format!("{folder}/team.json");
    let flow_file = format!("{folder}/flow.json");
    let readme_file = format!("{folder}/README.md");
    real(dir, "teams", true)?;
    real(dir, &folder, true)?;
    for file in [&bundle_file, &meta_file, &flow_file, &readme_file] {
        real(dir, file, false)?;
    }
    let skills_dir = format!("{folder}/skills");
    real(dir, &skills_dir, true)?;
    for f in &skills.files {
        let mut at = format!("{skills_dir}/{}", f.skill);
        real(dir, &at, true)?;
        let parts: Vec<&str> = f.file.split('/').collect();
        for (i, part) in parts.iter().enumerate() {
            at = format!("{at}/{part}");
            real(dir, &at, i < parts.len() - 1)?;
        }
    }
    // A shop that fails its check would not take the team's index entry
    // (--write leaves the index alone then), and its pull request could
    // never pass: the shop is fixed first. Only its index may be out of
    // date, since publish writes it.
    let before = check_shop(dir, false, None);
    if !before.problems.is_empty() {
        return Err(format!("the shop fails its check already: fix the shop first\n{}", before.problems.join("\n")));
    }
    let bundle_text = bundle.to_text();
    let mut files = vec![(bundle_file.clone(), bundle_text.clone())];
    let (old_version, flow) = if std::fs::symlink_metadata(dir.join(&folder)).is_ok() {
        let meta_text = read_capped(dir, &meta_file)?;
        let meta = parse_team_meta(&meta_text).map_err(|e| format!("{folder}/{e}"))?;
        // As committed: Git on Windows checks the file out with CRLF.
        let same_bundle = std::fs::read_to_string(dir.join(&bundle_file)).is_ok_and(|t| t.replace("\r\n", "\n") == bundle_text);
        let required = merged(&meta.required_skills, &skills.required);
        let same_skills = required == meta.required_skills
            && skill_files(dir, &folder).is_ok_and(|on_disk| {
                on_disk.len() == skills.files.len()
                    && on_disk.iter().zip(&skills.files).all(|(a, b)| (&a.skill, &a.file) == (&b.skill, &b.file) && same_bytes(&a.bytes, &b.bytes))
            });
        if same_bundle && same_skills && description.is_none_or(|d| d == meta.description) {
            return Err(format!("nothing to publish: {folder} is already this export"));
        }
        let version = bumped(&meta.version, bump).map_err(|e| format!("{meta_file}: {e}"))?;
        let mut value: serde_json::Value = serde_json::from_str(&meta_text).map_err(|e| format!("{meta_file}: {e}"))?;
        value["version"] = version.into();
        if let Some(d) = description {
            value["description"] = d.into();
        }
        if !required.is_empty() {
            value["requiredSkills"] = required.into();
        }
        files.push((meta_file, serde_json::to_string_pretty(&value).expect("team.json serializes") + "\n"));
        (Some(meta.version), read_capped(dir, &flow_file))
    } else {
        let Some(description) = description else {
            return Err(format!("{folder} is new to the shop: give it a description"));
        };
        let required = merged(&[], &skills.required);
        let meta = TeamMeta { version: "1.0.0".into(), description: description.into(), license: None, required_skills: required.clone() };
        let entry = index_entry(bundle, &meta, &shop.license).map_err(|e| format!("{bundle_file}: {e}"))?;
        let mut value = serde_json::json!({ "version": meta.version, "description": description });
        if !required.is_empty() {
            value["requiredSkills"] = required.into();
        }
        let meta_text = serde_json::to_string_pretty(&value).expect("team.json serializes") + "\n";
        let flow = first_flow(&entry.members);
        files.push((meta_file, meta_text));
        files.push((flow_file, flow.clone()));
        files.push((readme_file, first_readme(&shop.name, &entry)));
        (None, Ok(flow))
    };
    // The team as `shop check` will read it, checked before anything is
    // written: a refused publish leaves the shop as it was.
    let texts = Texts { bundle: Ok(bundle_text), meta: Ok(files[1].1.clone()), flow };
    let (bundle, meta, _) = folder_of(&folder, &bundle.team, &shop.license, texts).map_err(|p| p.join("\n"))?;
    let mut problems = bundle_problems(dir, &folder, &bundle, &meta, &skills.files);
    // The shop as it will be: what is there, less the files and skills
    // this replaces, plus what it writes (index.json's change aside).
    let size = |file: &String| std::fs::symlink_metadata(dir.join(file)).map_or(0, |m| m.len());
    let replaced = files.iter().map(|(file, _)| size(file)).sum::<u64>() + tree_bytes(&dir.join(&skills_dir), false).unwrap_or(0);
    let added = files.iter().map(|(_, text)| text.len() as u64).sum::<u64>() + skills.files.iter().map(|f| f.bytes.len() as u64).sum::<u64>();
    let now = tree_bytes(dir, true).map_err(|e| format!("could not read the shop: {e}"))?;
    problems.extend(shop_size_problem(now.saturating_sub(replaced) + added));
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    let index_before = std::fs::read(dir.join("index.json")).ok();
    let mut written = Vec::new();
    for (file, text) in files {
        let path = dir.join(&file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("could not create {}: {e}", parent.display()))?;
        }
        std::fs::write(&path, text).map_err(|e| format!("could not write {}: {e}", path.display()))?;
        written.push(file);
    }
    let removed = ship_skills(dir, &skills_dir, &skills.files, &mut written)?;
    let check = check_shop(dir, true, None);
    if !check.problems.is_empty() || check.index_stale {
        return Err(format!(
            "{folder} is written, but index.json could not be: {}",
            check.problems.first().map_or("it is not what the team folders give", String::as_str)
        ));
    }
    if std::fs::read(dir.join("index.json")).ok() != index_before {
        written.push("index.json".into());
    }
    Ok(Published { folder, old_version, version: meta.version, written, removed })
}

/// Whether a skill file in the clone, `there`, is `shipped`: a text one
/// as committed, since Git on Windows checks it out with CRLF.
fn same_bytes(there: &[u8], shipped: &[u8]) -> bool {
    let lf = |b: &[u8]| std::str::from_utf8(b).ok().map(|t| t.replace("\r\n", "\n"));
    there == shipped || lf(there).is_some_and(|t| Some(t) == lf(shipped))
}

/// `old` and `new` together, sorted, each once.
fn merged(old: &[String], new: &[String]) -> Vec<String> {
    old.iter().chain(new).cloned().collect::<BTreeSet<_>>().into_iter().collect()
}

/// Makes `skills_dir` of the shop at `dir` hold exactly `files`: what is
/// there and not among them removed, its emptied folders too, and each
/// missing or different one written, into `written`. Answers what was
/// removed. The way to each was checked to hold no link; a link found
/// inside is removed as itself, never followed. Only inside
/// `skills_dir`, in a git work tree: what is removed is in its history.
fn ship_skills(dir: &Path, skills_dir: &str, files: &[SkillFile], written: &mut Vec<String>) -> Result<Vec<String>, String> {
    let wanted: BTreeMap<String, &[u8]> =
        files.iter().map(|f| (format!("{skills_dir}/{}/{}", f.skill, f.file), f.bytes.as_slice())).collect();
    let mut removed = Vec::new();
    let mut folders = Vec::new();
    let mut pending = vec![skills_dir.to_string()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(dir.join(&folder)) else { continue };
        folders.push(folder.clone());
        for entry in entries.flatten() {
            let path = format!("{folder}/{}", entry.file_name().to_string_lossy());
            let is_folder = std::fs::symlink_metadata(entry.path()).is_ok_and(|m| m.is_dir());
            if is_folder {
                pending.push(path);
            } else if !wanted.contains_key(&path) {
                std::fs::remove_file(entry.path()).map_err(|e| format!("could not remove {path}: {e}"))?;
                removed.push(path);
            }
        }
    }
    // Deepest first; a folder still holding something stays.
    for folder in folders.iter().rev() {
        let _ = std::fs::remove_dir(dir.join(folder));
    }
    for (file, bytes) in wanted {
        let path = dir.join(&file);
        if std::fs::read(&path).is_ok_and(|there| same_bytes(&there, bytes)) {
            continue;
        }
        let parent = path.parent().expect("a file in a folder");
        std::fs::create_dir_all(parent).map_err(|e| format!("could not create {}: {e}", parent.display()))?;
        if std::fs::symlink_metadata(&path).is_ok() {
            std::fs::remove_file(&path).map_err(|e| format!("could not replace {file}: {e}"))?;
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, bytes))
            .map_err(|e| format!("could not write {file}: {e}"))?;
        written.push(file);
    }
    removed.sort();
    Ok(removed)
}

/// Refuses `path` of the shop at `dir` when it is there as anything but
/// a real folder (`folder`) or file: a link most of all.
fn real(dir: &Path, path: &str, folder: bool) -> Result<(), String> {
    let Ok(meta) = std::fs::symlink_metadata(dir.join(path)) else {
        return Ok(());
    };
    let what = if folder { "folder" } else { "file" };
    match (meta.file_type().is_symlink(), if folder { meta.is_dir() } else { meta.is_file() }) {
        (true, _) => Err(format!("{path}: a link, not a {what}")),
        (false, false) => Err(format!("{path}: not a {what}")),
        (false, true) => Ok(()),
    }
}

/// `version`, a MAJOR.MINOR.PATCH team.json has passed, raised by `bump`.
fn bumped(version: &str, bump: Bump) -> Result<String, String> {
    let too_large = || format!("version `{version}` is too large to raise");
    let n: Vec<u64> = version.split('.').map(|p| p.parse().map_err(|_| too_large())).collect::<Result<_, _>>()?;
    let up = |part: u64| part.checked_add(1).ok_or_else(too_large);
    let (major, minor, patch) = (n[0], n[1], n[2]);
    Ok(match bump {
        Bump::Major => format!("{}.0.0", up(major)?),
        Bump::Minor => format!("{major}.{}.0", up(minor)?),
        Bump::Patch => format!("{major}.{minor}.{}", up(patch)?),
    })
}

/// What `mira team publish` leaves in a shop's working copy: the team
/// written, then committed on a branch of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedBranch {
    pub published: Published,
    /// `publish/<team>-<version>`.
    pub branch: String,
    pub commit: String,
    /// The branch the clone was on before, to go back to; `None` when it
    /// was on no branch.
    pub was_on: Option<String>,
}

/// [`publish_team`] into the shop's git work tree at `dir`, a clone of
/// the author's fork, then a branch `publish/<team>-<version>` with that
/// commit on it, for a pull request. Refused with nothing written when
/// the tree has changes of its own, which the commit would mix in, or
/// when that branch is already there. The commit is the person's, by
/// their git identity; nothing is pushed.
pub fn publish_branch(
    dir: &Path,
    bundle: &Bundle,
    skills: &ShippedSkills,
    bump: Bump,
    description: Option<&str>,
) -> Result<PublishedBranch, String> {
    if git_at(dir, &["rev-parse", "--is-inside-work-tree"]).ok().flatten().as_deref() != Some("true") {
        return Err(format!("{} is not a git work tree: publish into a clone of your fork of the shop", dir.display()));
    }
    let status = git_at(dir, &["status", "--porcelain"])?.unwrap_or_default();
    if let Some(first) = status.lines().next() {
        // `XY path`, its leading space trimmed away with the output's.
        let path = first.trim_start_matches(|c| c != ' ').trim_start();
        return Err(format!("{}: `{path}` is not committed: commit or stash it first", dir.display()));
    }
    let version = next_version(dir, &bundle.team, bump)?;
    let branch = format!("publish/{}-{version}", bundle.team);
    // A team name may hold `..`, which no branch name may.
    if !matches!(git_at(dir, &["check-ref-format", "--branch", &branch]), Ok(Some(_))) {
        return Err(format!("`{branch}` is not a name git takes for a branch: publish the team under another name"));
    }
    if git_at(dir, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")])?.is_some() {
        return Err(format!("branch `{branch}` is already there: this version was published; remove the branch or raise --bump"));
    }
    // Else the commit fails after the files are written.
    if !matches!(git_at(dir, &["var", "GIT_COMMITTER_IDENT"]), Ok(Some(_))) {
        return Err("git has no name or email for your commits: set them with git config user.name and user.email".into());
    }
    let was_on = git_must(dir, &["branch", "--show-current"])?;
    let was_on = (!was_on.is_empty()).then_some(was_on);
    let start = git_must(dir, &["rev-parse", "HEAD"])?;
    let published = publish_team(dir, bundle, skills, bump, description)?;
    let folder = published.folder.clone();
    let subject = match published.old_version {
        None => format!("Add {} {version}", bundle.team),
        Some(_) => format!("Update {} to {version}", bundle.team),
    };
    let before = was_on.as_deref().map_or("the commit it was on".to_string(), |b| format!("branch {b}"));
    let back = match &was_on {
        Some(b) => format!("git switch {b}"),
        None => format!("git switch --detach {start}"),
    };
    let left = |e: String, on: &str, staged: bool, switched: bool| {
        let staged = if staged { " and staged" } else { "" };
        let off = if switched { format!(", then {back} && git branch -D {branch}") } else { String::new() };
        format!(
            "{e}\n{folder} and index.json are written{staged}, not committed, on {on}: commit them with git commit, \
             or put the clone back with git restore --staged --worktree . and git clean -fd -- {folder}{off}"
        )
    };
    git_must(dir, &["switch", "-q", "-c", &branch]).map_err(|e| left(e, &before, false, false))?;
    let on = format!("branch {branch}");
    let mut add = vec!["add", "--"];
    add.extend([folder.as_str(), "index.json"].into_iter().filter(|p| dir.join(p).exists()));
    git_must(dir, &add).map_err(|e| left(e, &on, false, true))?;
    let commit = ["commit", "-q", "-m", &subject, "-m", "Published with mira team publish."];
    git_must(dir, &commit).map_err(|e| left(e, &on, true, true))?;
    let commit = git_must(dir, &["rev-parse", "HEAD"])?;
    Ok(PublishedBranch { published, branch, commit, was_on })
}

/// The version publishing `team` with `bump` gives it: 1.0.0 for a
/// team new to the shop at `dir`.
fn next_version(dir: &Path, team: &str, bump: Bump) -> Result<String, String> {
    if !is_name(team) {
        return Err(format!("`{team}` is not a team name"));
    }
    let folder = format!("teams/{team}");
    if std::fs::symlink_metadata(dir.join(&folder)).is_err() {
        return Ok("1.0.0".into());
    }
    let meta = parse_team_meta(&read_capped(dir, &format!("{folder}/team.json"))?).map_err(|e| format!("{folder}/{e}"))?;
    bumped(&meta.version, bump).map_err(|e| format!("{folder}/team.json: {e}"))
}

/// `git push -u origin <branch>` from `dir`, in the person's terminal:
/// it may ask for their credentials, so nothing turns prompts off and
/// its output is theirs to read.
pub fn push(dir: &Path, branch: &str) -> Result<(), String> {
    // Not proc::command: on Windows that hides the console a prompt needs.
    let mut git = std::process::Command::new("git");
    git.args(["push", "-u", "origin", branch]).current_dir(dir);
    #[cfg(test)]
    tests::without_the_persons_config(&mut git);
    let status = git.status().map_err(|e| format!("could not run git: {e}"))?;
    match status.success() {
        true => Ok(()),
        false => Err(format!("git push -u origin {branch} failed")),
    }
}

/// Whether the shop clone at `dir` has a remote `name`.
pub fn has_remote(dir: &Path, name: &str) -> bool {
    matches!(git_at(dir, &["remote", "get-url", name]), Ok(Some(_)))
}

/// The host of the shop clone's `origin`, to pick the tool that opens a
/// pull request there.
pub fn origin_host(dir: &Path) -> Option<String> {
    let url = git_at(dir, &["remote", "get-url", "origin"]).ok()??;
    host_of(&url).map(String::from)
}

/// The host of a git remote: `https://host/…`, `ssh://user@host:22/…`,
/// `user@host:path`. `None` for a path with no host.
fn host_of(url: &str) -> Option<&str> {
    let authority = match url.split_once("://") {
        Some((_, rest)) => rest.split('/').next()?,
        None => url.split_once(':').filter(|(left, _)| !left.contains('/'))?.0,
    };
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = host.split(':').next()?;
    (!host.is_empty()).then_some(host)
}

/// git, run as [`git_at`] runs it, where any exit but 0 is a failure.
fn git_must(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_at(dir, args)?.ok_or_else(|| format!("git {} failed", args[0]))
}

/// A new team's flow.json: the person gives the lead the task, and the
/// lead gives each other member work, all in one phase.
fn first_flow(members: &[ShopMember]) -> String {
    let lead = members.iter().find(|m| m.lead).map_or("", |m| m.name.as_str());
    let mut edges = vec![serde_json::json!({ "id": "task", "from": "person", "to": lead, "label": "task" })];
    for m in members.iter().filter(|m| !m.lead) {
        edges.push(serde_json::json!({ "id": format!("to-{}", m.name), "from": lead, "to": m.name, "label": "work" }));
    }
    let ids: Vec<&serde_json::Value> = edges.iter().map(|e| &e["id"]).collect();
    let flow = serde_json::json!({
        "miradorFlow": 1,
        "actors": [{ "id": "person", "label": "The person" }],
        "edges": edges,
        "phases": [{ "name": "work", "edges": ids }],
        "subagents": [],
    });
    serde_json::to_string_pretty(&flow).expect("a flow serializes") + "\n"
}

/// A new team's README.md, from what the shop knows of it, for its
/// author to write on.
fn first_readme(shop: &str, entry: &ShopTeam) -> String {
    let mut members = String::new();
    for m in &entry.members {
        let lead = if m.lead { ", the lead" } else { "" };
        members.push_str(&format!("- **{}**, on role `{}`{lead}\n", m.name, m.role));
    }
    let lead = entry.members.iter().find(|m| m.lead).map_or("the lead", |m| m.name.as_str());
    let others: Vec<String> = entry.members.iter().filter(|m| !m.lead).map(|m| format!("**{}**", m.name)).collect();
    let work = match others.as_slice() {
        [] => format!("**{lead}** takes the task and does it."),
        [one] => format!("**{lead}** takes the task and hands the work to {one}."),
        [rest @ .., last] => format!("**{lead}** takes the task and hands the work to {} and {last}.", rest.join(", ")),
    };
    let team = &entry.name;
    format!(
        "# {team}\n\n{}\n\n## Members\n\n{members}\n## What it is for\n\n{work}\n\n## How to use it\n\n\
         ```bash\nmira team install {shop}/{team}\nmira team start {team}\n```\n\nThen give {lead} the task.\n",
        entry.description
    )
}

/// The commit `name` names in the git work tree at `dir`.
fn base_commit(dir: &Path, name: &str) -> Result<String, String> {
    if name.starts_with('-') {
        return Err(format!("--base `{name}`: a ref does not start with `-`"));
    }
    let inside = git_at(dir, &["rev-parse", "--is-inside-work-tree"]).map_err(|e| format!("--base: {e}"))?;
    if inside.as_deref() != Some("true") {
        return Err(format!("--base: {} is not in a git work tree", dir.display()));
    }
    git_at(dir, &["rev-parse", "--verify", "--quiet", &format!("{name}^{{commit}}")])?
        .ok_or_else(|| format!("--base `{name}`: no such commit here"))
}

/// Whether the team folder `folder` changed since `commit` (the ref
/// `name`), a file not yet added counted, and if it did, that its
/// version went up from what it was there. A team new since, or whose
/// team.json there does not parse, has nothing to compare.
fn version_problem(dir: &Path, folder: &str, name: &str, commit: &str, version: &str) -> Result<(), String> {
    let git_at = |args: &[&str]| git_at(dir, args).map_err(|e| format!("{folder}: could not compare it with {name}: {e}"));
    // `--quiet` exits 1 on a difference: no output, so `None`.
    let changed = git_at(&["diff", "--quiet", "--no-ext-diff", commit, "--", folder])?.is_none()
        || git_at(&["ls-files", "--others", "--exclude-standard", "--", folder])?.is_some_and(|out| !out.is_empty());
    if !changed {
        return Ok(());
    }
    let file = format!("{folder}/team.json");
    if git_at(&["ls-tree", "--name-only", commit, "--", &file])?.is_none_or(|listed| listed.is_empty()) {
        return Ok(());
    }
    // `./` makes the path the work tree's, from `dir`, not the repository's root.
    let Some(text) = git_at(&["show", &format!("{commit}:./{file}")])? else {
        return Ok(());
    };
    let Ok(was) = parse_team_meta(&text) else {
        return Ok(());
    };
    let numbers = |v: &str| v.split('.').map(|n| n.parse::<u64>().ok()).collect::<Option<Vec<_>>>();
    match (numbers(&was.version), numbers(version)) {
        (Some(before), Some(now)) if now <= before => Err(match now == before {
            true => format!("{folder}: changed since {name}, but its version is still {version}"),
            false => format!("{folder}: changed since {name}, but its version went from {} to {version}", was.version),
        }),
        _ => Ok(()),
    }
}

/// `git args` in `dir`, as a check runs it: never a prompt, and git's
/// English. Its output trimmed when it succeeds, `None` when it exits 1
/// (no such object, or a difference), and git's words on any other exit.
fn git_at(dir: &Path, args: &[&str]) -> Result<Option<String>, String> {
    let mut git = crate::proc::command("git");
    git.args(args).current_dir(dir).env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C");
    #[cfg(test)]
    tests::without_the_persons_config(&mut git);
    let out = git.output().map_err(|e| format!("could not run git: {e}"))?;
    match out.status.code() {
        Some(0) => Ok(Some(String::from_utf8_lossy(&out.stdout).trim().to_string())),
        Some(1) => Ok(None),
        _ => Err(git_words(&String::from_utf8_lossy(&out.stderr))),
    }
}

/// What a team import would refuse in `bundle`, the skills its roles
/// name that neither come with it nor are required, a skill it carries
/// that no role names, and a path of one computer in any of its files.
fn bundle_problems(dir: &Path, folder: &str, bundle: &Bundle, meta: &TeamMeta, skills: &[SkillFile]) -> Vec<String> {
    let mut problems = Vec::new();
    let bundle_file = format!("{folder}/{}.mirador-team.json", bundle.team);
    // Into the person's own place, as `mira team install` does by default.
    // Nothing is written: the place is only read, to see what is there.
    let nowhere = Places { repo: None, global: dir.join(folder).join(".no-place") };
    if let Err(e) = crate::team_bundle::plan(bundle, skills, &nowhere, RoleSource::Global, None) {
        problems.push(format!("{bundle_file}: {e}"));
    }
    let mut named = BTreeSet::new();
    for file in &bundle.files {
        if file.kind == Kind::Role {
            if let Ok((role, _)) = crate::roles::parse_role(&file.name, &file.text) {
                named.extend(role.skills.unwrap_or_default());
            }
        }
        if let Some(path) = machine_path(&file.text) {
            let kind = crate::team_bundle::word(file.kind);
            problems.push(format!("{bundle_file}: {kind} `{}` holds `{path}`, a path of one computer", file.name));
        }
    }
    for f in skills {
        if let Some(path) = std::str::from_utf8(&f.bytes).ok().and_then(machine_path) {
            problems.push(format!("{folder}/skills/{}/{}: holds `{path}`, a path of one computer", f.skill, f.file));
        }
    }
    let carried: BTreeSet<String> = skills.iter().map(|f| f.skill.clone()).collect();
    for skill in carried.iter().filter(|s| !named.contains(*s)) {
        problems.push(format!("{folder}/skills/{skill}: no role of the team names skill `{skill}`"));
    }
    for skill in named.iter().filter(|s| !carried.contains(*s) && !meta.required_skills.contains(*s)) {
        problems.push(format!(
            "{folder}: a role names skill `{skill}`, which is neither in skills/{skill}/SKILL.md nor in team.json's `requiredSkills`"
        ));
    }
    problems
}

/// The first path of [`MACHINE_PATHS`] in `text`, from where it starts
/// to the next space or quote.
fn machine_path(text: &str) -> Option<&str> {
    let at = MACHINE_PATHS
        .iter()
        .filter_map(|path| {
            text.match_indices(path).map(|(at, _)| at).find(|&at| {
                path.starts_with('.') || !text[..at].ends_with(|c: char| c.is_alphanumeric() || "._-".contains(c))
            })
        })
        .min()?;
    let rest = &text[at..];
    let end = rest.find(|c: char| c.is_whitespace() || "\"'`)".contains(c)).unwrap_or(rest.len());
    Some(&rest[..end])
}

/// A team's entry in the index, as the format derives it from its
/// folder: members from the team file, in its order and named as Mirador
/// names them; a member on a role the bundle carries with that role's
/// harness and model, one on a built-in with neither.
pub fn index_entry(bundle: &Bundle, meta: &TeamMeta, shop_license: &str) -> Result<ShopTeam, String> {
    let Some(team_file) = bundle.files.iter().find(|f| f.kind == Kind::Team && f.name == bundle.team) else {
        return Err(format!("the bundle has no team file for `{}`", bundle.team));
    };
    let (team, _) = crate::teams::parse_team(&team_file.name, Path::new(""), team_file.from, &team_file.text)?;
    let roles: Vec<AgentRole> = bundle
        .files
        .iter()
        .filter(|f| f.kind == Kind::Role)
        .map(|f| crate::roles::parse_role(&f.name, &f.text).map(|(r, _)| r).map_err(|e| format!("role `{}`: {e}", f.name)))
        .collect::<Result<_, _>>()?;
    let mut members = Vec::new();
    for seat in crate::teams::seats(&team) {
        let (harness, model) = match roles.iter().find(|r| r.name == seat.role) {
            Some(role) => (Some(crate::agents::program_of(role.harness).to_string()), role.model.clone()),
            None if bundle.builtins.iter().any(|b| b.kind == Kind::Role && b.name == seat.role) => (None, None),
            None => return Err(format!("the team's member role `{}` is not in the bundle", seat.role)),
        };
        members.push(ShopMember { name: seat.name, role: seat.role, harness, model, lead: seat.lead });
    }
    let distinct = |of: fn(&ShopMember) -> Option<&String>| {
        members.iter().filter_map(of).cloned().collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>()
    };
    Ok(ShopTeam {
        name: bundle.team.clone(),
        description: meta.description.clone(),
        version: meta.version.clone(),
        license: meta.license.clone().unwrap_or_else(|| shop_license.to_string()),
        path: format!("teams/{}", bundle.team),
        harnesses: distinct(|m| m.harness.as_ref()),
        models: distinct(|m| m.model.as_ref()),
        members,
    })
}

/// The first place, as `members[2].harness`, where `a` and `b` differ:
/// fields in the order they are written, so the first one the index has.
fn first_difference(a: &serde_json::Value, b: &serde_json::Value, at: String) -> Option<String> {
    use serde_json::Value;
    let field = |k: &str| if at.is_empty() { k.to_string() } else { format!("{at}.{k}") };
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => x
            .iter()
            .find_map(|(k, v)| first_difference(v, y.get(k).unwrap_or(&Value::Null), field(k)))
            .or_else(|| y.keys().find(|k| !x.contains_key(*k)).map(|k| field(k))),
        (Value::Array(x), Value::Array(y)) => (0..x.len().max(y.len())).find_map(|i| match (x.get(i), y.get(i)) {
            (Some(v), Some(w)) => first_difference(v, w, format!("{at}[{i}]")),
            _ => Some(format!("{at}[{i}]")),
        }),
        _ => (a != b).then_some(at),
    }
}

/// A file of the fetched shop at `dir`, refused unread when over the cap.
fn read_capped(dir: &Path, file: &str) -> Result<String, String> {
    let path = dir.join(file);
    let meta = std::fs::symlink_metadata(&path).map_err(|_| format!("{file}: missing from the shop"))?;
    if !meta.is_file() {
        return Err(format!("{file}: not a file"));
    }
    if meta.len() > MAX_TEXT as u64 {
        return Err(format!("{file}: larger than {} KB", MAX_TEXT / 1024));
    }
    std::fs::read_to_string(&path).map_err(|e| format!("{file}: {e}"))
}

/// Where `team install` takes a team from: a listed shop by its name, or
/// a remote by its URL, which is not added to the list. Answers the
/// shop's name when it is listed, and the URL.
pub fn source(shops: &[Shop], from: &str) -> Result<(Option<String>, String), String> {
    let from = from.trim();
    if let Some(shop) = shops.iter().find(|s| s.name == from || s.url == from) {
        return Ok((Some(shop.name.clone()), shop.url.clone()));
    }
    if is_name(from) {
        let names: Vec<&str> = shops.iter().map(|s| s.name.as_str()).collect();
        return Err(format!("there is no shop `{from}`: the shops are {}", names.join(", ")));
    }
    check_url(from)?;
    Ok((None, from.to_string()))
}

/// What a team installed from a shop was installed from: the shop's URL,
/// the commit fetched, the team's folder there and its version. An
/// update compares a later fetch with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub url: String,
    pub commit: String,
    pub path: String,
    pub version: String,
}

/// Writes `pin` beside the team file `plan` installed, as
/// `<team>.shop.json`, the team named as installed. The catalog reads
/// only `*.md` in a teams directory (`roles::catalog`), so no loader sees
/// it as a team.
pub fn write_pin(plan: &TeamImportPlan, pin: &Pin) -> Result<PathBuf, String> {
    let Some(team_file) = plan.files.iter().find(|f| f.kind == CatalogKind::Team) else {
        return Err(format!("the install of `{}` wrote no team file", plan.team));
    };
    let path = Path::new(&team_file.path).with_file_name(format!("{}.shop.json", plan.team));
    let text = serde_json::to_string_pretty(pin).map_err(|e| e.to_string())? + "\n";
    std::fs::write(&path, text).map_err(|e| format!("could not write {}: {e}", path.display()))?;
    Ok(path)
}

/// Removes what fetching `url` left in the app's cache.
pub fn forget(url: &str) -> Result<(), String> {
    forget_in(url, &cache_dir())
}

fn forget_in(url: &str, cache: &Path) -> Result<(), String> {
    let lock = key_lock(&cache_key(url));
    let _held = held(&lock);
    clear_leftovers(cache, &cache_key(url));
    remove(&cache.join(cache_key(url)))
}

/// A fresh shallow clone into a folder of its own, which then replaces
/// `<key>`, with its key's lock held by the caller ([`fetched_in`]):
/// nothing of an earlier fetch survives into the next, and a failed one
/// leaves the earlier in place. That lock reaches only this app, and a
/// git a quit app started runs on until it is done, so each fetch
/// clones into a new `<key>.<pid>-<n>-<nanos>.tmp`, never one met
/// before: a pid comes back, on Windows soon. It holds that folder's
/// [`TmpLock`] from before the folder exists until it is renamed.
fn fetch_into(url: &str, cache: &Path, max_bytes: u64) -> Result<Fetched, String> {
    std::fs::create_dir_all(cache).map_err(|e| format!("could not create {}: {e}", cache.display()))?;
    let key = cache_key(url);
    let dir = cache.join(&key);
    clear_leftovers(cache, &key);
    static FETCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = FETCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let tmp = cache.join(format!("{key}.{}-{n}-{nanos}.tmp", std::process::id()));
    let _lock = TmpLock::take(&tmp)?;
    let ssh = ssh_command(env_var("GIT_SSH_COMMAND"), config_ssh_command(), env_var("GIT_SSH"));
    let mut clone = crate::proc::command("git");
    clone
        // Quiet, so a refusal starts with git's error rather than its
        // "Cloning into <the cache's path>"; errors still reach stderr.
        .args(["clone", "--quiet", "--depth", "1", "--no-tags", "--single-branch"])
        .args(["-c", "http.lowSpeedLimit=1000", "-c", "http.lowSpeedTime=30"])
        // A link in a shop checks out as a small file holding its target,
        // so nothing in the cache points outside it.
        .args(["-c", "core.symlinks=false", "--"])
        .arg(url)
        .arg(&tmp)
        // Never a password prompt: the fetch runs in the background and
        // nobody is there to answer it. A refusal says how to set one up.
        .env("GIT_TERMINAL_PROMPT", "0")
        // An empty askpass is none, so git falls to the terminal prompt
        // turned off above, rather than open a dialog. This is read from
        // git's prompt.c, not checked against a host that asks.
        .env("GIT_ASKPASS", "")
        // A shop has no use for LFS, and a smudge would download files
        // the size cap never sees.
        .env("GIT_LFS_SKIP_SMUDGE", "1")
        // git's English, which `login_hint` reads.
        .env("LC_ALL", "C");
    match ssh {
        Some(command) => clone.env("GIT_SSH_COMMAND", command),
        None => clone.env_remove("GIT_SSH_COMMAND"),
    };
    let clone = clone.output().map_err(|e| format!("could not run git: {e}"))?;
    if !clone.status.success() {
        remove(&tmp)?;
        let stderr = String::from_utf8_lossy(&clone.stderr);
        let words = git_words(&stderr);
        return Err(match login_hint(&stderr) {
            Some(hint) => format!("{words}\n{hint}"),
            None => words,
        });
    }
    let fetched = tree_bytes(&tmp, true)
        .map_err(|e| format!("could not read the shop: {e}"))
        .and_then(|bytes| match bytes > max_bytes {
            true => Err(format!("the shop is larger than {} MB: refused", max_bytes / (1024 * 1024))),
            false => head(&tmp),
        });
    let commit = match fetched {
        Ok(commit) => commit,
        Err(e) => {
            remove(&tmp)?;
            return Err(e);
        }
    };
    remove(&dir)?;
    std::fs::rename(&tmp, &dir).map_err(|e| format!("could not move the shop into {}: {e}", dir.display()))?;
    Ok(Fetched { dir, commit })
}

fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn config_ssh_command() -> Option<String> {
    let out = crate::proc::command("git").args(["config", "--get", "core.sshCommand"]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The `GIT_SSH_COMMAND` for a fetch: the person's own ssh, as git
/// would pick it (`GIT_SSH_COMMAND`, then `core.sshCommand`, then the
/// program `GIT_SSH` names), made never to prompt. PuTTY's plink takes
/// no `-o` and refuses the line, so a plink is left as the person set
/// it; `None` leaves `GIT_SSH_COMMAND` unset, for git to run `GIT_SSH`
/// itself. A plink is known by its file name only: one behind a wrapper
/// named otherwise (`ssh.variant=plink` set by hand) still gets the `-o`
/// options and fails with plink's own error. `GIT_SSH` is a path, not a
/// command, and git hands the line to a shell, so the path goes in
/// single quotes: `C:\Program Files\…`, a UNC `\\server\share\…` and
/// a `$` or a backquote all reach git whole.
fn ssh_command(env: Option<String>, config: Option<String>, git_ssh: Option<String>) -> Option<String> {
    const NEVER_PROMPT: &str = " -o BatchMode=yes -o ConnectTimeout=15";
    let set = |value: Option<String>| value.filter(|v| !v.trim().is_empty());
    if let Some(command) = set(env).or(set(config)) {
        return Some(match is_plink(first_word(&command)) {
            true => command,
            false => command + NEVER_PROMPT,
        });
    }
    match set(git_ssh) {
        Some(path) if is_plink(&path) => None,
        Some(path) => Some(format!("'{}'{NEVER_PROMPT}", path.replace('\'', r"'\''"))),
        None => Some(format!("ssh{NEVER_PROMPT}")),
    }
}

/// A command's program: its first word, or its first quoted string.
fn first_word(command: &str) -> &str {
    let command = command.trim_start();
    match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(rest),
        None => command.split_whitespace().next().unwrap_or(command),
    }
}

/// plink, or TortoisePlink, as git itself tells them: by the program's
/// file name, whatever its case.
fn is_plink(program: &str) -> bool {
    program.rsplit(['/', '\\']).next().unwrap_or(program).to_lowercase().contains("plink")
}

/// git's stderr as shown to the person: no control character but the
/// newline, so no escape sequence a server sent, and its last 10 lines.
fn git_words(stderr: &str) -> String {
    let clean: String = stderr.chars().filter(|&c| c == '\n' || !c.is_control()).collect();
    let lines: Vec<&str> = clean.trim().lines().collect();
    lines[lines.len().saturating_sub(10)..].join("\n")
}

fn head(repo: &Path) -> Result<String, String> {
    let out = crate::proc::command("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repo)
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The bytes of the files under `dir`, the clone's `.git` aside. A link
/// counts as itself, never what it points to.
fn tree_bytes(dir: &Path, top: bool) -> std::io::Result<u64> {
    let mut total = 0;
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if top && entry.file_name() == ".git" {
            continue;
        }
        let meta = std::fs::symlink_metadata(entry.path())?;
        total += if meta.is_dir() { tree_bytes(&entry.path(), false)? } else { meta.len() };
    }
    Ok(total)
}

/// A fetch's exclusive lock on `<folder>.lock`, held while the folder
/// is its own. The system lets it go when the app dies, however it
/// dies, so a lock another app can take says its maker is gone, where a
/// pid would not: another app may hold it by then.
struct TmpLock {
    file: Option<std::fs::File>,
    path: PathBuf,
}

impl TmpLock {
    fn take(folder: &Path) -> Result<TmpLock, String> {
        let path = lock_path(folder);
        let file = std::fs::File::create_new(&path).map_err(|e| format!("could not create {}: {e}", path.display()))?;
        let lock = TmpLock { file: Some(file), path };
        if let Some(file) = &lock.file {
            file.lock().map_err(|e| format!("could not lock {}: {e}", lock.path.display()))?;
        }
        Ok(lock)
    }
}

impl Drop for TmpLock {
    fn drop(&mut self) {
        // Closed, and so unlocked, first: Windows deletes no file held
        // locked.
        drop(self.file.take());
        let _ = std::fs::remove_file(&self.path);
    }
}

fn lock_path(folder: &Path) -> PathBuf {
    let mut name = folder.as_os_str().to_owned();
    name.push(".lock");
    PathBuf::from(name)
}

/// Clears what other apps' fetches of `key` left in `cache`: each
/// `<key>.….tmp` whose lock its maker no longer holds, with the lock
/// file, and the `<key>.tmp` of a Mirador before locks. A folder whose
/// lock is held is a fetch at work and is never touched. A lock taken
/// before its folder exists is one a fetch has made and not yet locked,
/// so it is let go and left. A git a quit app started may still be
/// writing in a folder, so a folder that will not go is left, with its
/// lock, for the next fetch or forget: this app's clone has its own. A
/// lone empty lock, of an app that died between making its lock and its
/// folder, or after git removed a failed clone, is never cleared: it
/// cannot be told from one a fetch has just made.
fn clear_leftovers(cache: &Path, key: &str) {
    let _ = std::fs::remove_dir_all(cache.join(format!("{key}.tmp")));
    let Ok(entries) = std::fs::read_dir(cache) else { return };
    let prefix = format!("{key}.");
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(folder) = name.strip_suffix(".lock").filter(|f| f.starts_with(&prefix) && f.ends_with(".tmp")) else {
            continue;
        };
        let folder = cache.join(folder);
        let Ok(file) = std::fs::OpenOptions::new().write(true).open(entry.path()) else { continue };
        if file.try_lock().is_ok() && folder.exists() {
            // The lock goes only with its folder: a folder a git still
            // writes in may not go, and without its lock no later fetch
            // or forget would find it again.
            if std::fs::remove_dir_all(&folder).is_ok() || !folder.exists() {
                drop(file);
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

fn remove(dir: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("could not remove {}: {e}", dir.display())),
        _ => Ok(()),
    }
}

/// What to do when git's refusal means a host asked for a login.
fn login_hint(stderr: &str) -> Option<&'static str> {
    if stderr.contains("terminal prompts disabled") || stderr.contains("could not read Username") {
        return Some("The host asked for a login: set up a git credential helper for it, then try again.");
    }
    if stderr.contains("Permission denied (publickey") || stderr.contains("Host key verification failed") {
        return Some("The host refused ssh: add your key to it or to an ssh agent, and the host to known_hosts, then try again.");
    }
    None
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

    fn omakase() -> Vec<String> {
        ["planner", "worker", "reviewer"].map(String::from).to_vec()
    }

    #[test]
    fn the_official_flow_parses_against_its_members() {
        let flow = parse_flow(TEAM_FLOW, &omakase()).unwrap();
        assert_eq!(flow.actors, [FlowActor { id: "person".into(), label: "The person".into() }]);
        let edges: Vec<_> = flow.edges.iter().map(|e| (e.from.as_str(), e.to.as_str())).collect();
        assert_eq!(edges[0], ("person", "planner"));
        assert_eq!(edges.len(), 6);
        let phases: Vec<_> = flow.phases.iter().map(|p| (p.name.as_str(), p.edges.len(), p.repeat.as_deref())).collect();
        assert_eq!(phases, [("plan", 1, None), ("build", 4, Some("until every step is approved")), ("report", 1, None)]);
        assert!(flow.subagents.is_empty());
        let err = parse_flow(TEAM_FLOW, &["planner".to_string(), "worker".to_string()]).unwrap_err();
        assert_eq!(err, "flow.json: `edges[3].to` is `reviewer`, neither a member nor an actor");
    }

    /// Each way a flow can fail the format, by the field it names.
    #[test]
    fn a_flow_short_of_the_format_is_refused() {
        let base = || {
            serde_json::json!({
                "miradorFlow": 1,
                "actors": [{ "id": "person", "label": "The person" }],
                "edges": [
                    { "id": "ask", "from": "person", "to": "planner", "label": "task" },
                    { "id": "step", "from": "planner", "to": "worker", "label": "step" }
                ],
                "phases": [{ "name": "plan", "edges": ["ask"] }, { "name": "build", "edges": ["step"], "loop": "until approved" }],
                "subagents": [{ "member": "worker", "description": "Explores the code" }],
                "later": "ignored"
            })
        };
        let members = ["planner".to_string(), "worker".to_string()];
        assert!(parse_flow(&base().to_string(), &members).is_ok());
        type Change = fn(&mut serde_json::Value);
        let cases: [(&str, Change); 20] = [
            ("it has no `miradorFlow` version", |f| drop(f.as_object_mut().unwrap().remove("miradorFlow"))),
            ("flow.json: format version 2; this Mirador reads version 1", |f| f["miradorFlow"] = 2.into()),
            ("missing field `actors`", |f| drop(f.as_object_mut().unwrap().remove("actors"))),
            ("missing field `edges`", |f| drop(f.as_object_mut().unwrap().remove("edges"))),
            ("missing field `phases`", |f| drop(f.as_object_mut().unwrap().remove("phases"))),
            ("missing field `subagents`", |f| drop(f.as_object_mut().unwrap().remove("subagents"))),
            ("`actors[1].id` `person` is used twice", |f| { let actor = f["actors"][0].clone(); f["actors"].as_array_mut().unwrap().push(actor) }),
            ("`actors[0].id` is `worker`, a member's name", |f| f["actors"][0]["id"] = "worker".into()),
            ("`actors[0]` has an empty `id` or `label`", |f| f["actors"][0]["label"] = " ".into()),
            ("`edges[1].id` `ask` is used twice", |f| f["edges"][1]["id"] = "ask".into()),
            ("`edges[0]` has an empty `id` or `label`", |f| f["edges"][0]["id"] = "".into()),
            ("`edges[1].from` is `stranger`, neither a member nor an actor", |f| f["edges"][1]["from"] = "stranger".into()),
            ("`edges[0].to` is `ci`, neither a member nor an actor", |f| f["edges"][0]["to"] = "ci".into()),
            ("`phases[1].edges` names `stride`, which is no edge", |f| f["phases"][1]["edges"][0] = "stride".into()),
            ("edge `step` is in no phase", |f| drop(f["phases"].as_array_mut().unwrap().pop())),
            ("`phases[1].edges` is empty", |f| f["phases"][1]["edges"] = serde_json::json!([])),
            ("`phases[1].loop` is empty", |f| f["phases"][1]["loop"] = "  ".into()),
            ("edge `ask` is in phase `plan` and again in `build`", |f| f["phases"][1]["edges"].as_array_mut().unwrap().push("ask".into())),
            ("`phases[0].name` is empty", |f| f["phases"][0]["name"] = "".into()),
            ("`subagents[0].member` is `reviewer`, not a member", |f| f["subagents"][0]["member"] = "reviewer".into()),
        ];
        for (says, change) in cases {
            let mut flow = base();
            change(&mut flow);
            let err = parse_flow(&flow.to_string(), &members).unwrap_err();
            assert!(err.starts_with("flow.json: ") && err.contains(says), "{says}: {err}");
        }
        let mut flow = base();
        flow["subagents"][0]["description"] = "".into();
        assert!(parse_flow(&flow.to_string(), &members).unwrap_err().contains("`subagents[0].description` is empty"));
        let mut flow = base();
        flow["actors"][0]["label"] = "\u{1b}[2J".into();
        assert!(parse_flow(&flow.to_string(), &members).unwrap_err().contains("holds a control character"));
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
        assert_eq!(parse_team_meta(&skills).unwrap_err(), "team.json: `../x` in `requiredSkills` is neither a skill name nor `plugin:skill`");
        let plugin = TEAM_META.replacen('{', "{ \"requiredSkills\": [\"anthropic-skills:pdf\"],", 1);
        assert_eq!(parse_team_meta(&plugin).unwrap().required_skills, ["anthropic-skills:pdf"]);
        for bad in ["a:b:c", ":pdf", "pdf:", "a/b:c"] {
            let skills = TEAM_META.replacen('{', &format!("{{ \"requiredSkills\": [\"{bad}\"],"), 1);
            assert!(parse_team_meta(&skills).is_err(), "{bad}");
        }
        let skills = TEAM_META.replacen('{', "{ \"requiredSkills\": [\"pdf\"],", 1);
        assert_eq!(parse_team_meta(&skills).unwrap().required_skills, ["pdf"]);
    }

    /// A scratch directory of the test's own, empty.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mira-shop-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// git as a test runs it: never with the person's own config or
    /// identity, which would make a test pass or fail by their computer.
    pub(super) fn without_the_persons_config(git: &mut std::process::Command) {
        // In a folder this process made, which create_dir refuses to take
        // over: a file at a known path in a shared temp dir could have been
        // left there by anyone, with a core.fsmonitor to run.
        static EMPTY: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        let empty = EMPTY.get_or_init(|| {
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let folder = std::env::temp_dir().join(format!("mira-shop-gitconfig-{}-{nanos}", std::process::id()));
            std::fs::create_dir(&folder).unwrap();
            let file = folder.join("gitconfig");
            std::fs::File::create_new(&file).unwrap();
            file
        });
        git.env("GIT_CONFIG_GLOBAL", empty).env("GIT_CONFIG_NOSYSTEM", "1");
        for var in ["GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_COMMITTER_NAME", "GIT_COMMITTER_EMAIL"] {
            git.env_remove(var);
        }
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let mut git = crate::proc::command("git");
        git.args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]).args(args).current_dir(dir);
        without_the_persons_config(&mut git);
        let out = git.output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A work repository with `files` committed, and a bare one cloned
    /// from it to fetch: what a shop's remote is.
    fn shop_repo(root: &Path, files: &[(&str, &str)]) -> (PathBuf, PathBuf) {
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        git(&work, &["init", "-q", "-b", "main"]);
        commit(&work, files);
        git(root, &["clone", "-q", "--bare", "work", "origin.git"]);
        (work, root.join("origin.git"))
    }

    fn commit(work: &Path, files: &[(&str, &str)]) {
        for (name, text) in files {
            let path = work.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        git(work, &["add", "-A"]);
        git(work, &["commit", "-q", "-m", "files"]);
    }

    fn url(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    /// An install from the shop pane is of the commit read there.
    #[test]
    fn an_install_is_of_the_commit_read() {
        let fetched = Fetched { dir: PathBuf::new(), commit: "1111111aaaa".into() };
        assert_eq!(fetched.at(None), Ok(()));
        assert_eq!(fetched.at(Some("1111111aaaa")), Ok(()));
        assert_eq!(
            fetched.at(Some("2222222bbbb")).unwrap_err(),
            "the shop changed since you read it (now at 1111111, read at 2222222): read it again"
        );
    }

    #[test]
    fn a_fetch_gives_the_remotes_commit_and_files() {
        let root = scratch("fetch");
        let (_, origin) = shop_repo(&root, &[("shop.json", "{}")]);
        let fetched = fetch_into(&url(&origin), &root.join("cache"), MAX_SHOP_BYTES).unwrap();
        assert_eq!(fetched.commit, git(&origin, &["rev-parse", "HEAD"]));
        assert_eq!(fetched.dir, root.join("cache").join(cache_key(&url(&origin))));
        assert_eq!(std::fs::read_to_string(fetched.dir.join("shop.json")).unwrap(), "{}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The next fetch is a fresh clone: the new commit, and nothing of
    /// the old files left.
    #[test]
    fn a_second_fetch_replaces_the_first() {
        let root = scratch("refetch");
        let (work, origin) = shop_repo(&root, &[("old.json", "{}")]);
        let cache = root.join("cache");
        fetch_into(&url(&origin), &cache, MAX_SHOP_BYTES).unwrap();
        std::fs::remove_file(work.join("old.json")).unwrap();
        commit(&work, &[("new.json", "{}")]);
        git(&work, &["push", "-q", &url(&origin), "main"]);
        let fetched = fetch_into(&url(&origin), &cache, MAX_SHOP_BYTES).unwrap();
        assert_eq!(fetched.commit, git(&origin, &["rev-parse", "HEAD"]));
        assert!(fetched.dir.join("new.json").exists() && !fetched.dir.join("old.json").exists());
        // Forgetting the shop takes what another app's fetch of it left too.
        let leftover = dead_clone(&cache, &cache_key(&url(&origin)), "1-0-0");
        forget_in(&url(&origin), &cache).unwrap();
        assert!(!fetched.dir.exists(), "forgotten");
        assert!(!leftover.exists() && !lock_path(&leftover).exists(), "a leftover clone of it stays");
        forget_in(&url(&origin), &cache).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A clone a quit app left half written: its folder, and the lock
    /// file nobody holds any more.
    fn dead_clone(cache: &Path, key: &str, nonce: &str) -> PathBuf {
        let dir = cache.join(format!("{key}.{nonce}.tmp"));
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(lock_path(&dir), "").unwrap();
        dir
    }

    /// A thread writing files into `dir`, as a quit app's git goes on
    /// doing, from its first file on (waited for, never slept) until the
    /// answer is called; with `remake`, making the folder again whenever
    /// it is gone.
    fn busy(dir: &Path, remake: bool) -> impl FnOnce() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let stop = Arc::new(AtomicBool::new(false));
        std::fs::create_dir_all(dir).unwrap();
        let writer = {
            let (dir, stop) = (dir.to_path_buf(), stop.clone());
            std::thread::spawn(move || {
                let mut n = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    if remake {
                        let _ = std::fs::create_dir_all(&dir);
                    }
                    let _ = std::fs::write(dir.join(format!("f{n}")), "x");
                    n += 1;
                }
            })
        };
        while std::fs::read_dir(dir).map_or(true, |mut d| d.next().is_none()) {
            std::thread::yield_now();
        }
        move || {
            stop.store(true, Ordering::Relaxed);
            writer.join().unwrap();
        }
    }

    /// A quit app's git can go on writing into its own temporary folder
    /// after the app is gone. A fetch then clones into a folder of its
    /// own, and clears the folders other apps left when it can: one still
    /// written to stays, and stops nothing.
    #[test]
    fn a_fetch_is_not_stopped_by_another_apps_leftover_clone() {
        let root = scratch("leftover");
        let (_, origin) = shop_repo(&root, &[("shop.json", "{}")]);
        let cache = root.join("cache");
        let key = cache_key(&url(&origin));
        // A quit app's clone, dead and half written; and one still
        // written to as the fetch runs, in the folder every Mirador
        // cloned into before each had its own.
        let dead = dead_clone(&cache, &key, "1-0-0");
        let stop = busy(&cache.join(format!("{key}.tmp")), true);
        let fetched = fetch_into(&url(&origin), &cache, MAX_SHOP_BYTES);
        stop();
        let fetched = fetched.unwrap();
        assert_eq!(std::fs::read_to_string(fetched.dir.join("shop.json")).unwrap(), "{}");
        assert!(!dead.exists() && !lock_path(&dead).exists(), "the dead leftover stays");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Another app sharing the data directory, at work on the same shop,
    /// holds its folder's lock: that folder is left whole, while a dead
    /// one beside it is taken.
    #[test]
    fn a_fetch_leaves_a_clone_whose_lock_is_held() {
        let root = scratch("held");
        let (_, origin) = shop_repo(&root, &[("shop.json", "{}")]);
        let cache = root.join("cache");
        let key = cache_key(&url(&origin));
        let (working, dead) = (dead_clone(&cache, &key, "7-0-0"), dead_clone(&cache, &key, "8-0-0"));
        let held = std::fs::OpenOptions::new().write(true).open(lock_path(&working)).unwrap();
        held.lock().unwrap();
        fetch_into(&url(&origin), &cache, MAX_SHOP_BYTES).unwrap();
        assert!(working.join(".git/HEAD").exists() && lock_path(&working).exists(), "a clone at work was taken");
        assert!(!dead.exists() && !lock_path(&dead).exists(), "the dead leftover stays");
        // Not let go and cleared here: a git another test forks in that
        // moment holds the lock until it execs.
        drop(held);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A dead app's folder that will not go, its git still writing,
    /// keeps its lock, so that a later fetch or forget finds it again.
    #[test]
    fn a_leftover_that_will_not_go_keeps_its_lock() {
        let root = scratch("stuck");
        let (_, origin) = shop_repo(&root, &[("shop.json", "{}")]);
        let cache = root.join("cache");
        let dead = dead_clone(&cache, &cache_key(&url(&origin)), "9-0-0");
        // A folder made again once cleared would be one nobody cleared.
        let stop = busy(&dead, false);
        let fetched = fetch_into(&url(&origin), &cache, MAX_SHOP_BYTES);
        stop();
        fetched.unwrap();
        assert!(!dead.exists() || lock_path(&dead).exists(), "a leftover lost its lock");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A pid comes back, on Windows soon, so an app can meet the folder
    /// of one before it with its pid, its git still writing: each fetch
    /// takes a name never used, and so never waits on that folder.
    #[test]
    fn a_fetch_never_clones_into_a_folder_of_an_app_before_with_its_pid() {
        let root = scratch("same-pid");
        let (_, origin) = shop_repo(&root, &[("shop.json", "{}")]);
        let cache = root.join("cache");
        let stop = busy(&cache.join(format!("{}.{}.tmp", cache_key(&url(&origin)), std::process::id())), true);
        let fetched = fetch_into(&url(&origin), &cache, MAX_SHOP_BYTES);
        stop();
        assert_eq!(std::fs::read_to_string(fetched.unwrap().dir.join("shop.json")).unwrap(), "{}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// git's own words, and the earlier clone kept.
    #[test]
    fn a_failed_fetch_keeps_the_earlier_one() {
        let root = scratch("failed");
        let (_, origin) = shop_repo(&root, &[("shop.json", "{}")]);
        let cache = root.join("cache");
        let first = fetch_into(&url(&origin), &cache, MAX_SHOP_BYTES).unwrap();
        std::fs::rename(&origin, root.join("gone.git")).unwrap();
        let err = fetch_into(&url(&origin), &cache, MAX_SHOP_BYTES).unwrap_err();
        assert!(err.starts_with("fatal: "), "{err}");
        assert!(first.dir.join("shop.json").exists(), "the earlier clone is gone");
        let left: Vec<_> = std::fs::read_dir(&cache).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, [std::ffi::OsString::from(cache_key(&url(&origin)))], "a clone or its lock was left");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A refusal is git's error alone, not its "Cloning into …", which a
    /// `file://` remote prints before failing and which names the cache.
    #[test]
    fn a_refusal_starts_with_gits_error() {
        let root = scratch("quiet");
        let path = root.join("missing.git").to_string_lossy().replace('\\', "/");
        let remote = format!("file://{}{path}", if path.starts_with('/') { "" } else { "/" });
        let err = fetch_into(&remote, &root.join("cache"), MAX_SHOP_BYTES).unwrap_err();
        assert!(err.starts_with("fatal: ") && !err.contains("Cloning into"), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The cap counts the files, not git's history, and a refused shop
    /// leaves nothing in the cache.
    #[test]
    fn a_shop_over_the_cap_is_refused() {
        let root = scratch("cap");
        let (_, origin) = shop_repo(&root, &[("big.json", &"x".repeat(2000))]);
        let cache = root.join("cache");
        let err = fetch_into(&url(&origin), &cache, 1000).unwrap_err();
        assert!(err.contains("larger than"), "{err}");
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 0, "a clone was left");
        assert!(fetch_into(&url(&origin), &cache, 3000).is_ok(), "history counted against the cap");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// What is read is read with the cache held: the directory and the
    /// commit of this fetch.
    #[test]
    fn the_read_sees_the_fetch_it_follows() {
        let root = scratch("fetched");
        let (_, origin) = shop_repo(&root, &[("shop.json", "{}")]);
        let cache = root.join("cache");
        let (dir, commit, text) = fetched_in(&url(&origin), &cache, MAX_SHOP_BYTES, |f| {
            Ok((f.dir.clone(), f.commit.clone(), std::fs::read_to_string(f.dir.join("shop.json")).unwrap()))
        })
        .unwrap();
        assert_eq!((dir, commit, text.as_str()), (cache.join(cache_key(&url(&origin))), git(&origin, &["rev-parse", "HEAD"]), "{}"));
        let err = fetched_in(&url(&origin), &cache, MAX_SHOP_BYTES, |_| Err::<(), _>("refused".into())).unwrap_err();
        assert_eq!(err, "refused", "the read's error is the answer");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Each shop has its own lock: one held, by a fetch stuck on a slow
    /// host, does not hold up another shop's fetch.
    #[test]
    fn a_held_shop_does_not_hold_up_another() {
        let root = scratch("locks");
        let (_, origin) = shop_repo(&root, &[("shop.json", "{}")]);
        let cache = root.join("cache");
        let stuck = key_lock(&cache_key("https://slow.example.com/teams"));
        let _held = held(&stuck);
        let (done, finished) = std::sync::mpsc::channel();
        let remote = url(&origin);
        let fetch_cache = cache.clone();
        std::thread::spawn(move || done.send(fetched_in(&remote, &fetch_cache, MAX_SHOP_BYTES, |f| Ok(f.commit.clone()))));
        let commit = finished.recv_timeout(std::time::Duration::from_secs(60)).expect("the fetch waited on another shop's lock");
        assert_eq!(commit.unwrap(), git(&origin, &["rev-parse", "HEAD"]));
        forget_in(&url(&origin), &cache).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_refused_login_says_how_to_set_one_up() {
        let https = "fatal: could not read Username for 'https://git.example.com': terminal prompts disabled";
        assert!(login_hint(https).unwrap().contains("credential helper"));
        let key = "git@git.example.com: Permission denied (publickey).\nfatal: Could not read from remote repository.";
        assert!(login_hint(key).unwrap().contains("ssh agent"));
        assert!(login_hint("Host key verification failed.\nfatal: Could not read from remote repository.").unwrap().contains("known_hosts"));
        assert_eq!(login_hint("fatal: repository 'https://github.com/x/y/' not found"), None);
        assert_eq!(login_hint(""), None);
    }

    /// A cache directory keeps its name across Rust releases and runs:
    /// FNV-1a's own test vector, and the official shop's URL.
    #[test]
    fn the_cache_key_is_stable() {
        assert_eq!(cache_key("a"), "af63dc4c8601ec8c");
        assert_eq!(cache_key("https://github.com/SuperHomer/mirador-teams"), "876a094e8713ff7d");
    }

    #[test]
    fn the_persons_ssh_is_kept_and_made_never_to_prompt() {
        let some = |s: &str| Some(s.to_string());
        let tail = " -o BatchMode=yes -o ConnectTimeout=15";
        let ssh = |env, config, git_ssh| ssh_command(env, config, git_ssh).unwrap();
        assert_eq!(ssh(some("ssh -i ~/.ssh/work"), some("ssh -F cfg"), some("/opt/ssh")), format!("ssh -i ~/.ssh/work{tail}"));
        assert_eq!(ssh(None, some("ssh -F cfg"), some("/opt/ssh")), format!("ssh -F cfg{tail}"));
        assert_eq!(ssh(None, None, None), format!("ssh{tail}"));
        assert_eq!(ssh(some(""), None, some(" ")), format!("ssh{tail}"));
    }

    /// `GIT_SSH` comes last, in single quotes since it is a path a shell
    /// reads: a space, a UNC path's backslashes, a `$`, a backquote and a
    /// quote of its own all reach git whole.
    #[test]
    fn git_ssh_is_kept_when_no_command_is_set() {
        let some = |s: &str| Some(s.to_string());
        let tail = " -o BatchMode=yes -o ConnectTimeout=15";
        let windows = r"C:\Windows\System32\OpenSSH\ssh.exe";
        assert_eq!(ssh_command(None, None, some(windows)), Some(format!("'{windows}'{tail}")));
        let spaced = r"C:\Program Files\Git\usr\bin\ssh.exe";
        assert_eq!(ssh_command(some(" "), None, some(spaced)), Some(format!("'{spaced}'{tail}")));
        let unc = r"\\server\share\ssh.exe";
        assert_eq!(ssh_command(None, None, some(unc)), Some(format!("'{unc}'{tail}")));
        assert_eq!(ssh_command(None, None, some("/opt/$HOME`x`/o'k/ssh")), Some(format!(r"'/opt/$HOME`x`/o'\''k/ssh'{tail}")));
    }

    /// plink refuses `-o`, so it is left as set: in a command as is, and
    /// as `GIT_SSH` for git to run itself.
    #[test]
    fn plink_is_left_as_the_person_set_it() {
        let some = |s: &str| Some(s.to_string());
        let quoted = r#""C:\Program Files\PuTTY\plink.exe" -batch"#;
        assert_eq!(ssh_command(some(quoted), None, None), some(quoted));
        assert_eq!(ssh_command(None, some("/usr/bin/plink -batch"), None), some("/usr/bin/plink -batch"));
        assert_eq!(ssh_command(None, None, some(r"C:\Program Files\TortoiseGit\bin\TortoisePlink.exe")), None);
        assert_eq!(ssh_command(None, None, some("/usr/local/bin/PLINK")), None);
        let tail = " -o BatchMode=yes -o ConnectTimeout=15";
        assert_eq!(ssh_command(some("ssh -o ProxyCommand=plink"), None, None), Some(format!("ssh -o ProxyCommand=plink{tail}")));
    }

    /// A link checks out as a file holding its target, never a link out
    /// of the cache.
    #[cfg(unix)]
    #[test]
    fn a_link_in_a_shop_is_a_plain_file() {
        let root = scratch("link");
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", work.join("link")).unwrap();
        let (_, origin) = shop_repo(&root, &[("shop.json", "{}")]);
        let fetched = fetch_into(&url(&origin), &root.join("cache"), MAX_SHOP_BYTES).unwrap();
        let link = fetched.dir.join("link");
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_file());
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "/etc/passwd");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn gits_words_lose_escapes_and_keep_the_end() {
        assert_eq!(git_words("fatal: \u{1b}[31mno\u{1b}[0m\r\n"), "fatal: [31mno[0m");
        let long: String = (1..=30).map(|i| format!("line {i}\n")).collect();
        let words = git_words(&long);
        assert_eq!(words.lines().count(), 10);
        assert!(words.starts_with("line 21\n") && words.ends_with("line 30"), "{words}");
    }

    const TEAM_README: &str = r#"# omakase-claude

A planner, a worker and a Claude Code reviewer, working the omakase way.

## What it is for

The planner owns the task. It splits it into small steps and hands them to
the worker one at a time. After each step, the reviewer reads the diff and
answers the planner with APPROVE or CHANGES. When every step is approved,
the planner tells you what changed. Nobody pushes or merges: you do.

```
you      ──task──────────────▶ planner
planner  ──step──────────────▶ worker     ┐
worker   ──done──────────────▶ planner    │ until every step
planner  ──review────────────▶ reviewer   │ is approved
reviewer ──APPROVE / CHANGES─▶ planner    ┘
planner  ──what changed──────▶ you
```

## How to use it

```bash
mira team import omakase-claude.mirador-team.json        # read the plan
mira team import omakase-claude.mirador-team.json --yes  # install it
mira team start omakase-claude                           # or from the palette
```

Then give the planner the task.

## What it needs

- Claude Code.
- The planner and the worker are Mirador's built-in omakase roles, so they
  run on the harness and model your Mirador ships for them.
- The reviewer runs `claude-fable-5-2`. It is denied file edits, `git push`
  and `gh pr merge`.
"#;
    const TEAM_FLOW: &str = r#"{
  "miradorFlow": 1,
  "actors": [{ "id": "person", "label": "The person" }],
  "edges": [
    { "id": "task", "from": "person", "to": "planner", "label": "task" },
    { "id": "step", "from": "planner", "to": "worker", "label": "step" },
    { "id": "done", "from": "worker", "to": "planner", "label": "done" },
    { "id": "review", "from": "planner", "to": "reviewer", "label": "review" },
    { "id": "verdict", "from": "reviewer", "to": "planner", "label": "APPROVE / CHANGES" },
    { "id": "report", "from": "planner", "to": "person", "label": "what changed" }
  ],
  "phases": [
    { "name": "plan", "edges": ["task"] },
    { "name": "build", "edges": ["step", "done", "review", "verdict"], "loop": "until every step is approved" },
    { "name": "report", "edges": ["report"] }
  ],
  "subagents": []
}
"#;
    const TEAM_BUNDLE: &str = r#"{
  "miradorTeamBundle": 1,
  "team": "omakase-claude",
  "files": [
    {
      "kind": "team",
      "name": "omakase-claude",
      "from": "global",
      "text": "---\ndescription: A planner, a worker and a Claude Code reviewer, working the Rails doctrine's way\nway: omakase\nlayout: columns\nmembers:\n  - role: omakase-planner\n    name: planner\n    lead: true\n  - role: omakase-worker\n    name: worker\n  - role: omakase-claude-reviewer\n    name: reviewer\n---\nThe planner owns the task: it splits it into small steps and hands them to\nthe worker one at a time, waiting for each. When a step is done, the\nplanner asks the reviewer, who reads the diff and answers the planner with\nAPPROVE or CHANGES. The planner decides what happens next, and tells the\nperson when the task is done. Nobody pushes or merges: a person does.\n"
    },
    {
      "kind": "role",
      "name": "omakase-claude-reviewer",
      "from": "global",
      "text": "---\ndescription: Reviews each step's diff against the omakase way, never edits — on Claude Code\nmodel: claude-fable-5-2\ntools:\n  deny: [\"Edit\", \"Write\", \"NotebookEdit\", \"Bash(git push *)\", \"Bash(*git push*)\", \"Bash(*gh pr merge*)\"]\n---\nYou are the reviewer. You read changes; you never edit files. (`mira`\nbelow is the command your team section names, by its full path.)\n\nWhen you are asked to review a step:\n\n1. Read the uncommitted change (`git diff`, and `git status` for new files)\n   and enough of the code around it to judge it.\n2. Judge it against the task the planner gave and the team's way of\n   working: is it the simplest thing that works, in the codebase's own\n   conventions, with tests that pin its behavior? Look for bugs first,\n   then for needless code, abstraction or dependencies, then for names.\n3. Answer the planner — a message, since it is not watching your screen:\n   `mira agent send planner \"APPROVE step 2: <one line why>\"`, or\n   `mira agent send planner \"CHANGES step 2: 1. … 2. …\"` — each change\n   concrete, with the file and what to do instead. If the request names\n   a card, answer with `--card <id>` after `send planner`.\n\nBe short. Approve what is good enough; do not ask for polish that does not\nchange what the code does or how clearly it reads.\n"
    }
  ],
  "builtins": [
    {
      "kind": "role",
      "name": "omakase-planner"
    },
    {
      "kind": "role",
      "name": "omakase-worker"
    },
    {
      "kind": "way",
      "name": "omakase"
    }
  ]
}
"#;

    /// The official shop as published, in a repository of its own.
    fn official_shop(root: &Path) -> PathBuf {
        let (_, origin) = shop_repo(
            root,
            &[
                ("shop.json", SHOP),
                ("index.json", INDEX),
                ("teams/omakase-claude/README.md", TEAM_README),
                ("teams/omakase-claude/flow.json", TEAM_FLOW),
                ("teams/omakase-claude/team.json", TEAM_META),
                ("teams/omakase-claude/omakase-claude.mirador-team.json", TEAM_BUNDLE),
            ],
        );
        origin
    }

    /// The official shop browsed: its commit, its one team, and the
    /// built-in planner and worker on this Mirador's own harness and model.
    #[test]
    fn browsing_a_shop_gives_its_teams_at_its_commit() {
        let root = scratch("browse");
        let origin = official_shop(&root);
        let shop = Shop { name: "mirador-teams".into(), url: url(&origin) };
        let browsed = browse_in(&shop, &root.join("cache")).unwrap();
        assert_eq!((browsed.name.as_str(), browsed.error.as_deref()), ("mirador-teams", None));
        assert!(browsed.official);
        assert_eq!(browsed.commit, Some(git(&origin, &["rev-parse", "HEAD"])));
        assert_eq!(browsed.teams.len(), 1);
        let planner = crate::builtin::of("roles").find(|(_, name, _)| name == "omakase-planner").unwrap();
        let planner = crate::roles::parse_role("omakase-planner", planner.2).unwrap().0;
        let members = &browsed.teams[0].members;
        assert_eq!((members[0].harness.as_deref(), members[0].model.clone()), (Some("claude"), planner.model));
        assert_eq!((members[2].harness.as_deref(), members[2].model.as_deref()), (Some("claude"), Some("claude-fable-5-2")));
        assert_eq!(browsed.teams[0].models, ["claude-fable-5-2"], "nothing else recomputed");
        let other = Shop { name: "acme".into(), url: url(&origin) };
        assert!(!browse_in(&other, &root.join("cache")).unwrap().official, "the name decides, not the content");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_shop_without_a_readable_index_cannot_be_browsed() {
        let root = scratch("browse-bad");
        let (_, origin) = shop_repo(&root, &[("shop.json", SHOP)]);
        let shop = Shop { name: "x".into(), url: url(&origin) };
        assert!(browse_in(&shop, &root.join("cache")).unwrap_err().starts_with("index.json: "));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A built-in role gets this Mirador's harness and model; a role the
    /// index gives a harness keeps the index's; any other stays empty.
    #[test]
    fn a_member_on_a_built_in_role_is_filled_from_this_mirador() {
        let member = |role: &str, harness: Option<&str>, model: Option<&str>| cmux_protocol::ShopMember {
            name: role.into(),
            role: role.into(),
            harness: harness.map(Into::into),
            model: model.map(Into::into),
            lead: false,
        };
        let mut teams = parse_index(INDEX).unwrap();
        teams[0].members = vec![
            member("builtin", None, None),
            member("filed", Some("codex"), None),
            member("unknown", None, None),
            member("builtin", Some("claude"), Some("haiku")),
        ];
        let builtin = AgentRole {
            name: "builtin".into(),
            harness: cmux_protocol::Harness::Codex,
            model: Some("gpt-6".into()),
            ..serde_json::from_value(serde_json::json!({ "name": "builtin" })).unwrap()
        };
        with_builtin_roles(&mut teams, &[builtin]);
        let got: Vec<_> = teams[0].members.iter().map(|m| (m.harness.as_deref(), m.model.as_deref())).collect();
        assert_eq!(got, [(Some("codex"), Some("gpt-6")), (Some("codex"), None), (None, None), (Some("claude"), Some("haiku"))]);
    }

    /// The official shop's files as published, in a directory as a fetch
    /// leaves them, with `change` applied to `(path, text)` first.
    fn official_dir(name: &str, change: impl Fn(&str, &str) -> Option<String>) -> PathBuf {
        let dir = scratch(name);
        for (file, text) in [
            ("shop.json", SHOP),
            ("index.json", INDEX),
            ("teams/omakase-claude/README.md", TEAM_README),
            ("teams/omakase-claude/flow.json", TEAM_FLOW),
            ("teams/omakase-claude/team.json", TEAM_META),
            ("teams/omakase-claude/omakase-claude.mirador-team.json", TEAM_BUNDLE),
        ] {
            if let Some(text) = change(file, text) {
                std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
                std::fs::write(dir.join(file), text).unwrap();
            }
        }
        dir
    }

    fn as_published(_: &str, text: &str) -> Option<String> {
        Some(text.into())
    }

    /// The official shop as a git work tree: a first commit with its
    /// shop.json alone, tagged `empty`, then the rest on `main`.
    fn official_repo(name: &str) -> PathBuf {
        let dir = official_dir(name, as_published);
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["add", "shop.json"]);
        git(&dir, &["commit", "-q", "-m", "shop"]);
        git(&dir, &["tag", "empty"]);
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "teams"]);
        dir
    }

    /// The problems of a check against `base`, the index's aside.
    fn based(dir: &Path, base: &str) -> Vec<String> {
        check_shop(dir, false, Some(base)).problems
    }

    /// A team changed since the base raises its version; one unchanged or
    /// new since has nothing to raise.
    #[test]
    fn a_changed_team_raises_its_version() {
        let dir = official_repo("base");
        let none = Vec::<String>::new();
        assert_eq!(based(&dir, "main"), none, "unchanged");
        assert_eq!(based(&dir, "empty"), none, "a team new since the base");
        let readme = dir.join("teams/omakase-claude/README.md");
        std::fs::write(&readme, format!("{TEAM_README}\nMore.\n")).unwrap();
        assert_eq!(based(&dir, "main"), ["teams/omakase-claude: changed since main, but its version is still 1.0.0"]);
        let meta = dir.join("teams/omakase-claude/team.json");
        std::fs::write(&meta, TEAM_META.replacen("1.0.0", "0.10.0", 1)).unwrap();
        assert_eq!(based(&dir, "main"), ["teams/omakase-claude: changed since main, but its version went from 1.0.0 to 0.10.0"]);
        std::fs::write(&meta, TEAM_META.replacen("1.0.0", "1.0.10", 1)).unwrap();
        assert_eq!(based(&dir, "main"), none, "raised, compared as numbers");
        let check = check_shop(&dir, true, Some("main"));
        assert!(!check.index_stale && check.problems.is_empty(), "--write beside a raised version: {check:?}");

        git(&dir, &["checkout", "-q", "--", "."]);
        assert_eq!(based(&dir, "main"), none, "put back");
        std::fs::write(dir.join("teams/omakase-claude/NOTES.md"), "not added yet").unwrap();
        assert_eq!(based(&dir, "main"), ["teams/omakase-claude: changed since main, but its version is still 1.0.0"], "an untracked file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The base's team.json that does not parse compares nothing.
    #[test]
    fn a_base_whose_team_json_does_not_parse_compares_nothing() {
        let dir = official_repo("base-unparsed");
        std::fs::write(dir.join("teams/omakase-claude/team.json"), "{").unwrap();
        git(&dir, &["commit", "-q", "-am", "broken"]);
        std::fs::write(dir.join("teams/omakase-claude/team.json"), TEAM_META).unwrap();
        assert_eq!(based(&dir, "main"), Vec::<String>::new());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_base_is_a_commit_of_the_shops_work_tree() {
        let dir = official_repo("base-refused");
        assert_eq!(based(&dir, "-x"), ["--base `-x`: a ref does not start with `-`"]);
        assert_eq!(based(&dir, "nope"), ["--base `nope`: no such commit here"]);
        let gone = "0".repeat(40);
        let err = version_problem(&dir, "teams/omakase-claude", "main", &gone, "1.0.0").unwrap_err();
        assert!(err.starts_with("teams/omakase-claude: could not compare it with main: fatal: "), "{err}");
        let plain = official_dir("base-plain", as_published);
        let problems = based(&plain, "main");
        assert!(problems.len() == 1 && problems[0].starts_with("--base: fatal: not a git repository"), "{problems:?}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&plain);
    }

    /// A new shop passes the check as written, its index the one the
    /// check derives.
    #[test]
    fn a_new_shop_passes_its_check() {
        let root = scratch("new");
        let dir = root.join("acme-teams");
        let (info, written) = new_shop(&dir, &NewShop::default()).unwrap();
        assert_eq!((info.name.as_str(), info.license.as_str(), info.maintainer), ("acme-teams", "MIT", None));
        assert_eq!(written, ["shop.json", "index.json", "teams/.gitkeep", ".gitignore", "README.md", ".github/workflows/check.yml"]);
        let check = check_shop(&dir, false, None);
        assert_eq!((check.problems.clone(), check.index_stale, check.teams), (vec![], false, 0));
        assert_eq!(check.index.unwrap(), std::fs::read_to_string(dir.join("index.json")).unwrap());
        assert!(std::fs::read_to_string(dir.join("README.md")).unwrap().contains("mira team install acme-teams/<team>"));

        let given = NewShop { name: Some("acme"), description: Some("Acme's teams"), license: Some("Apache-2.0"), maintainer: Some("Acme") };
        new_shop(&root.join("given"), &given).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("given/shop.json")).unwrap(),
            "{\n  \"miradorShop\": 1,\n  \"name\": \"acme\",\n  \"description\": \"Acme's teams\",\n  \"maintainer\": \"Acme\",\n  \"license\": \"Apache-2.0\"\n}\n"
        );
        std::fs::create_dir(root.join("empty")).unwrap();
        assert!(new_shop(&root.join("empty"), &NewShop::default()).is_ok(), "an empty folder");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_new_shop_is_refused_before_anything_is_written() {
        let root = scratch("new-refused");
        let refused = |dir: &str, new: NewShop| {
            let err = new_shop(&root.join(dir), &new).unwrap_err();
            assert!(!root.join(dir).join("shop.json").exists(), "{dir}: written");
            err
        };
        assert!(refused("my teams", NewShop::default()).contains("give it one with --name"), "a folder's name that is no shop name");
        assert!(refused("ok", NewShop { name: Some("../x"), ..NewShop::default() }).contains("not a shop name"));
        assert!(refused("ok", NewShop { license: Some(" "), ..NewShop::default() }).contains("no `license`"));
        assert!(refused("ok", NewShop { description: Some("two\nlines"), ..NewShop::default() }).contains("control character"));
        std::fs::create_dir_all(root.join("full")).unwrap();
        std::fs::write(root.join("full/notes.md"), "mine").unwrap();
        assert!(refused("full", NewShop::default()).contains("already there and not an empty folder"));
        assert_eq!(std::fs::read_to_string(root.join("full/notes.md")).unwrap(), "mine");
        std::fs::write(root.join("file"), "").unwrap();
        assert!(new_shop(&root.join("file"), &NewShop::default()).is_err(), "a file");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The official shop passes, and the index its folders give is the
    /// published index.json, to the byte.
    #[test]
    fn the_official_shop_passes_its_check() {
        let dir = official_dir("check", as_published);
        let check = check_shop(&dir, false, None);
        assert_eq!(check.problems, Vec::<String>::new());
        assert_eq!((check.name.as_deref(), check.teams, check.index_stale), (Some("mirador-teams"), 1, false));
        assert_eq!(check.index.as_deref(), Some(INDEX));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The reviewer's role text in the official bundle, as JSON escapes it.
    const REVIEWER_FRONT: &str = r"---\ndescription: Reviews each step";

    /// Each kind of problem, by its words, with what else the shop holds.
    #[test]
    fn a_shop_short_of_the_format_has_its_problems_listed() {
        let check = |name: &str, change: &dyn Fn(&str, &str) -> Option<String>, extra: &dyn Fn(&Path), says: &str| {
            let dir = official_dir(name, change);
            extra(&dir);
            let check = check_shop(&dir, false, None);
            assert!(check.problems.iter().any(|p| p.contains(says)), "{name}: {:?}", check.problems);
            let _ = std::fs::remove_dir_all(&dir);
            check
        };
        let none = |_: &Path| {};
        let in_file = |suffix: &'static str, from: &'static str, to: &'static str| {
            move |file: &str, text: &str| Some(if file.ends_with(suffix) { text.replacen(from, to, 1) } else { text.into() })
        };
        let unlicensed = check("unlicensed", &in_file("shop.json", r#""license": "MIT""#, r#""license": """#), &none, "shop.json: no `license`");
        assert_eq!(unlicensed.index, None, "an index without the shop's license");
        let stray = |dir: &Path| std::fs::write(dir.join("teams/notes.txt"), "x").unwrap();
        check("stray", &as_published, &stray, "teams/notes.txt: not a team folder");
        let dir = official_dir("finder", as_published);
        std::fs::write(dir.join("teams/.DS_Store"), "x").unwrap();
        std::fs::create_dir_all(dir.join("teams/omakase-claude/skills")).unwrap();
        std::fs::write(dir.join("teams/omakase-claude/skills/.DS_Store"), "x").unwrap();
        assert_eq!(check_shop(&dir, false, None).problems, Vec::<String>::new(), "a Finder file is a problem");
        let _ = std::fs::remove_dir_all(&dir);
        let without_flow = |file: &str, text: &str| (!file.ends_with("/flow.json")).then(|| text.to_string());
        check("no-flow", &without_flow, &none, "teams/omakase-claude/flow.json: missing from the shop");
        let other = in_file(".mirador-team.json", r#""team": "omakase-claude""#, r#""team": "other""#);
        check("other-team", &other, &none, "the bundle is team `other`, not `omakase-claude`");
        let no_way = in_file(".mirador-team.json", r#""builtins": ["#, r#""builtins": [{ "kind": "way", "name": "no-such-way" },"#);
        check("import", &no_way, &none, "omakase-claude.mirador-team.json: this Mirador has no built-in way of working `no-such-way`");
        check("version", &in_file("/team.json", "1.0.0", "1.0"), &none, "teams/omakase-claude/team.json: version `1.0`");
        let stranger = in_file("/flow.json", r#""to": "reviewer""#, r#""to": "stranger""#);
        check("flow", &stranger, &none, "teams/omakase-claude/flow.json: `edges[3].to` is `stranger`");
        let home = in_file(".mirador-team.json", "You are the reviewer.", "You are the reviewer (see /Users/someone/notes.md).");
        check("home", &home, &none, "role `omakase-claude-reviewer` holds `/Users/someone/notes.md`, a path of one computer");
        let charter = in_file(".mirador-team.json", "The planner owns the task", "The planner reads /home/someone/plan.md and owns the task");
        check("charter", &charter, &none, "team `omakase-claude` holds `/home/someone/plan.md`, a path of one computer");

        let wants_pdf = in_file(".mirador-team.json", REVIEWER_FRONT, r"---\nskills: [pdf]\ndescription: Reviews each step");
        check("unshipped-skill", &wants_pdf, &none, "a role names skill `pdf`, which is neither in skills/pdf/SKILL.md nor in team.json's `requiredSkills`");
        let skill = |name: &'static str, file: &'static str| {
            move |dir: &Path| {
                std::fs::create_dir_all(dir.join("teams/omakase-claude/skills").join(name)).unwrap();
                std::fs::write(dir.join("teams/omakase-claude/skills").join(name).join(file), "# skill").unwrap();
            }
        };
        check("unnamed-skill", &as_published, &skill("charts", "SKILL.md"), "teams/omakase-claude/skills/charts: no role of the team names skill `charts`");
        check("no-skill-md", &wants_pdf, &skill("pdf", "skill.txt"), "teams/omakase-claude/skills/pdf: no SKILL.md in it");
        let dir = official_dir("shipped", wants_pdf);
        skill("pdf", "SKILL.md")(&dir);
        assert_eq!(check_shop(&dir, false, None).problems, Vec::<String>::new(), "a skill shipped with its team");
        let _ = std::fs::remove_dir_all(&dir);
        let dir = official_dir("required", |file: &str, text: &str| {
            Some(match file {
                f if f.ends_with(".mirador-team.json") => text.replacen(REVIEWER_FRONT, r"---\nskills: [pdf]\ndescription: Reviews each step", 1),
                f if f.ends_with("/team.json") => text.replacen('{', r#"{ "requiredSkills": ["pdf"],"#, 1),
                _ => text.into(),
            })
        });
        assert_eq!(check_shop(&dir, false, None).problems, Vec::<String>::new(), "a skill the team requires");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every problem, not the first: of the shop, and of each team.
    #[test]
    fn a_check_lists_every_problem() {
        let dir = official_dir("every", |file: &str, text: &str| match file {
            "shop.json" => Some(text.replacen(r#""license": "MIT""#, r#""license": """#, 1)),
            f if f.ends_with("/README.md") => None,
            f if f.ends_with("/team.json") => Some(text.replacen("1.0.0", "one", 1)),
            _ => Some(text.into()),
        });
        let check = check_shop(&dir, false, None);
        assert_eq!(check.problems.len(), 3, "{:?}", check.problems);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_path_of_one_computer_is_found_where_a_path_starts() {
        for (text, found) in [
            ("run /Users/ana/bin/tool first", Some("/Users/ana/bin/tool")),
            ("`/home/ana/.cargo/bin`", Some("/home/ana/.cargo/bin")),
            (r"at C:\Users\ana\tools", Some(r"C:\Users\ana\tools")),
            ("at C:/Users/ana/tools.", Some("C:/Users/ana/tools.")),
            ("mira is /Applications/Mirador.app/Contents/MacOS/mira", Some(".app/Contents/MacOS/mira")),
            ("see https://example.com/home/docs", None),
            ("the ~/notes and $HOME/.config", None),
        ] {
            assert_eq!(machine_path(text), found, "{text}");
        }
    }

    /// An index out of date, or none, is the index's problem alone: what
    /// `--write` writes, and the shop passes after.
    #[test]
    fn a_stale_index_is_written_only_when_it_is_the_only_problem() {
        let stale = |file: &str, text: &str| match file {
            "index.json" => Some(text.replacen("1.0.0", "0.9.0", 1)),
            _ => Some(text.into()),
        };
        let dir = official_dir("stale", stale);
        let check = check_shop(&dir, false, None);
        assert_eq!((check.problems.len(), check.index_stale), (0, true));
        assert!(std::fs::read_to_string(dir.join("index.json")).unwrap().contains("0.9.0"), "written without --write");
        assert!(!check_shop(&dir, true, None).index_stale);
        assert_eq!(std::fs::read_to_string(dir.join("index.json")).unwrap(), INDEX);
        assert_eq!(check_shop(&dir, false, None), ShopCheck { name: Some("mirador-teams".into()), teams: 1, problems: vec![], index: Some(INDEX.into()), index_stale: false });
        std::fs::write(dir.join("index.json"), INDEX.replace('\n', "\r\n")).unwrap();
        assert_eq!(check_shop(&dir, false, None).problems, Vec::<String>::new());
        assert!(!check_shop(&dir, false, None).index_stale, "an index checked out with CRLF");
        std::fs::remove_file(dir.join("index.json")).unwrap();
        assert!(check_shop(&dir, false, None).index_stale, "a missing index");
        let _ = std::fs::remove_dir_all(&dir);

        let dir = official_dir("stale-and-more", stale);
        std::fs::write(dir.join("teams/notes.txt"), "x").unwrap();
        let check = check_shop(&dir, true, None);
        assert!(check.index_stale && !check.problems.is_empty());
        assert!(std::fs::read_to_string(dir.join("index.json")).unwrap().contains("0.9.0"), "written beside another problem");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The official team passes, and the entry derived from its folder is
    /// the published index's, to the byte.
    #[test]
    fn the_official_team_agrees_with_its_index() {
        let dir = official_dir("team-in", as_published);
        let files = team_in(&dir, "omakase-claude").unwrap();
        assert_eq!(files.bundle.team, "omakase-claude");
        assert_eq!(files.meta.version, "1.0.0");
        let derived = index_entry(&files.bundle, &files.meta, "MIT").unwrap();
        assert_eq!(derived, parse_index(INDEX).unwrap()[0]);
        #[derive(serde::Serialize)]
        struct Index<'a> {
            #[serde(rename = "miradorShopIndex")]
            version: u64,
            teams: &'a [ShopTeam],
        }
        let written = serde_json::to_string_pretty(&Index { version: 1, teams: &[derived] }).unwrap() + "\n";
        assert_eq!(written, INDEX);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An index that calls the reviewer a built-in, with no harness or
    /// model, while the bundle ships its role file.
    #[test]
    fn an_index_that_lies_about_a_member_is_refused() {
        let lie = "\"role\": \"omakase-claude-reviewer\",\n          \"harness\": \"claude\",\n          \"model\": \"claude-fable-5-2\",";
        let dir = official_dir("team-lies", |file, text| {
            Some(if file == "index.json" { text.replace(lie, "\"role\": \"omakase-claude-reviewer\",") } else { text.into() })
        });
        assert_eq!(
            team_in(&dir, "omakase-claude").unwrap_err(),
            "index.json: team `omakase-claude`'s `members[2].harness` is not what its folder says: the index is out of date"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Each way a team's folder can fail its index or the format.
    #[test]
    fn a_team_folder_short_of_the_format_is_refused() {
        let check = |name: &str, change: &dyn Fn(&str, &str) -> Option<String>, extra: &dyn Fn(&Path), team: &str, says: &str| {
            let dir = official_dir(name, change);
            extra(&dir);
            let err = team_in(&dir, team).unwrap_err();
            assert!(err.contains(says), "{name}: {err}");
            let _ = std::fs::remove_dir_all(&dir);
        };
        let none = |_: &Path| {};
        let only_index = |file: &str, text: &str| (file == "shop.json" || file == "index.json").then(|| text.to_string());
        check("unlisted", &as_published, &none, "squad", "the shop has no team `squad`: its index lists omakase-claude");
        check("no-folder", &only_index, &none, "omakase-claude", "teams/omakase-claude: the index lists team `omakase-claude`, but the shop has no such folder");
        let without = |gone: &'static str| move |file: &str, text: &str| (!file.ends_with(&format!("/{gone}"))).then(|| text.to_string());
        for gone in ["README.md", "flow.json", "team.json", "omakase-claude.mirador-team.json"] {
            check(gone, &without(gone), &none, "omakase-claude", &format!("teams/omakase-claude/{gone}: missing from the shop"));
        }
        let other_team = |file: &str, text: &str| {
            Some(if file.ends_with(".mirador-team.json") { text.replacen("\"team\": \"omakase-claude\"", "\"team\": \"other\"", 1) } else { text.into() })
        };
        check("other-team", &other_team, &none, "omakase-claude", "the bundle is team `other`, not `omakase-claude`");
        #[cfg(unix)]
        {
            let pdf = |dir: &Path| {
                std::fs::create_dir_all(dir.join("teams/omakase-claude/skills/pdf")).unwrap();
                std::fs::write(dir.join("teams/omakase-claude/skills/pdf/SKILL.md"), "# pdf").unwrap();
            };
            let linked = |dir: &Path| {
                pdf(dir);
                std::os::unix::fs::symlink("/etc/hosts", dir.join("teams/omakase-claude/skills/pdf/hosts")).unwrap();
            };
            check("skill-link", &as_published, &linked, "omakase-claude", "skills/pdf/hosts: a link, which a skill cannot carry");
            let linked_skill = |dir: &Path| {
                std::fs::create_dir_all(dir.join("teams/omakase-claude/skills")).unwrap();
                std::os::unix::fs::symlink("/etc", dir.join("teams/omakase-claude/skills/pdf")).unwrap();
            };
            check("skill-dir-link", &as_published, &linked_skill, "omakase-claude", "skills/pdf: a link, not a folder");
            let plugins = |dir: &Path| {
                std::fs::create_dir_all(dir.join("teams/omakase-claude/skills/anthropic-skills:pdf")).unwrap();
                std::fs::write(dir.join("teams/omakase-claude/skills/anthropic-skills:pdf/SKILL.md"), "# pdf").unwrap();
            };
            check("plugin-skill", &as_published, &plugins, "omakase-claude", "skills/anthropic-skills:pdf: not a skill name");
        }
        let big = |dir: &Path| {
            std::fs::create_dir_all(dir.join("teams/omakase-claude/skills/pdf")).unwrap();
            std::fs::write(dir.join("teams/omakase-claude/skills/pdf/SKILL.md"), "x".repeat(MAX_TEXT + 1)).unwrap();
        };
        check("skill-big", &as_published, &big, "omakase-claude", "skills/pdf/SKILL.md: larger than");
        let stranger = |file: &str, text: &str| {
            Some(if file.ends_with("/flow.json") { text.replacen("\"to\": \"reviewer\"", "\"to\": \"stranger\"", 1) } else { text.into() })
        };
        check("stranger", &stranger, &none, "omakase-claude", "teams/omakase-claude/flow.json: `edges[3].to` is `stranger`, neither a member nor an actor");
    }

    #[test]
    fn a_team_comes_from_a_listed_shop_or_a_url() {
        let shops = [Shop { name: "acme".into(), url: "git@git.acme.example:teams.git".into() }];
        assert_eq!(source(&shops, " acme "), Ok((Some("acme".into()), "git@git.acme.example:teams.git".into())));
        assert_eq!(source(&shops, "git@git.acme.example:teams.git").unwrap().0.as_deref(), Some("acme"), "a listed URL");
        assert_eq!(source(&shops, "https://x.example/shop"), Ok((None, "https://x.example/shop".into())));
        assert_eq!(source(&shops, "other").unwrap_err(), "there is no shop `other`: the shops are acme");
        assert!(source(&shops, "/srv/shop.git").unwrap_err().contains("a local path is not a shop"));
    }

    #[test]
    fn the_pin_is_written_beside_the_installed_team_file() {
        let dir = scratch("pin");
        let plan = TeamImportPlan {
            team: "acme-squad".into(),
            target: cmux_protocol::RoleSource::Global,
            files: vec![cmux_protocol::PlannedFile {
                kind: CatalogKind::Team,
                name: "acme-squad".into(),
                path: dir.join("teams").join("acme-squad.md").to_string_lossy().into_owned(),
                state: cmux_protocol::PlannedState::New,
            }],
            skills: Vec::new(),
            builtins: Vec::new(),
            grants: Vec::new(),
            warnings: Vec::new(),
        };
        std::fs::create_dir_all(dir.join("teams")).unwrap();
        let pin = Pin { url: "https://x.example/shop".into(), commit: "abc".into(), path: "teams/squad".into(), version: "1.2.0".into() };
        let path = write_pin(&plan, &pin).unwrap();
        assert_eq!(path, dir.join("teams").join("acme-squad.shop.json"));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{\n  \"url\": \"https://x.example/shop\",\n  \"commit\": \"abc\",\n  \"path\": \"teams/squad\",\n  \"version\": \"1.2.0\"\n}\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The whole way from a shop's remote to an installed team: fetched,
    /// its folder checked, installed as `team import` installs, and the
    /// pin naming the commit fetched.
    #[test]
    fn a_team_installs_from_a_shop_with_its_pin() {
        let root = scratch("install");
        let origin = official_shop(&root);
        let fetched = fetch_into(&url(&origin), &root.join("cache"), MAX_SHOP_BYTES).unwrap();
        let files = team_in(&fetched.dir, "omakase-claude").unwrap();
        let places = crate::role_files::Places { repo: None, global: root.join("config") };
        let plan = crate::team_bundle::install(&files.bundle, &files.skills, &places, cmux_protocol::RoleSource::Global, None).unwrap();
        let pin = Pin { url: url(&origin), commit: fetched.commit.clone(), path: files.entry.path.clone(), version: files.meta.version.clone() };
        let path = write_pin(&plan, &pin).unwrap();
        assert_eq!(path, root.join("config").join("teams").join("omakase-claude.shop.json"));
        let written: Pin = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written.commit, git(&origin, &["rev-parse", "HEAD"]));
        assert_eq!((written.path.as_str(), written.version.as_str()), ("teams/omakase-claude", "1.0.0"));
        assert!(root.join("config").join("teams").join("omakase-claude.md").exists());
        assert!(root.join("config").join("roles").join("omakase-claude-reviewer.md").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A shop team's skills install in a folder named for the team, beside
    /// its file, where nothing that reads `teams/` looks: every file of
    /// them, text or not, and as `team import` installs the rest, new,
    /// the same, or refused with nothing written.
    #[test]
    fn a_teams_skills_install_with_it() {
        let root = scratch("skills");
        let wants_pdf = |file: &str, text: &str| {
            Some(match file {
                f if f.ends_with(".mirador-team.json") => text.replacen(REVIEWER_FRONT, r"---\nskills: [pdf]\ndescription: Reviews each step", 1),
                _ => text.into(),
            })
        };
        let dir = official_dir("skills-shop", wants_pdf);
        let skill = dir.join("teams/omakase-claude/skills/pdf");
        std::fs::create_dir_all(skill.join("scripts")).unwrap();
        std::fs::write(skill.join("SKILL.md"), "# pdf\n").unwrap();
        let script = b"#!/bin/sh\n\xff\x00 not text\n";
        std::fs::write(skill.join("scripts/fill.sh"), script).unwrap();
        std::fs::write(skill.join(".DS_Store"), "finder").unwrap();
        assert_eq!(check_shop(&dir, false, None).problems, Vec::<String>::new());

        let files = team_in(&dir, "omakase-claude").unwrap();
        let carried: Vec<(&str, &str)> = files.skills.iter().map(|f| (f.skill.as_str(), f.file.as_str())).collect();
        assert_eq!(carried, [("pdf", "SKILL.md"), ("pdf", "scripts/fill.sh")]);
        let config = root.join("config");
        let places = crate::role_files::Places { repo: None, global: config.clone() };
        let install = |rename| crate::team_bundle::install(&files.bundle, &files.skills, &places, RoleSource::Global, rename);
        let states = |plan: &TeamImportPlan| plan.skills.iter().map(|f| f.state).collect::<Vec<_>>();
        use cmux_protocol::PlannedState::{Conflict, New, Same};

        let plan = install(None).unwrap();
        assert_eq!(states(&plan), [New, New]);
        // One component a join: compared as a string, `a/b` in a join
        // keeps its slash on Windows, where the plan's path has `\`.
        let installed = ["teams", "omakase-claude", "skills", "pdf"].iter().fold(config.clone(), |p, c| p.join(c));
        assert_eq!(plan.skills[1].path, installed.join("scripts").join("fill.sh").to_string_lossy());
        assert_eq!(std::fs::read(installed.join("SKILL.md")).unwrap(), b"# pdf\n");
        assert_eq!(std::fs::read(installed.join("scripts/fill.sh")).unwrap(), script);
        let catalog = crate::roles::catalog_in(None, &config, &[]);
        assert!(catalog.teams.iter().any(|t| t.name == "omakase-claude"));
        assert_eq!(catalog.problems, Vec::<String>::new(), "the skills folder is not read as a team");

        assert_eq!(states(&install(None).unwrap()), [Same, Same]);
        std::fs::write(installed.join("SKILL.md"), "# mine\n").unwrap();
        std::fs::remove_file(installed.join("scripts/fill.sh")).unwrap();
        let plan = crate::team_bundle::plan(&files.bundle, &files.skills, &places, RoleSource::Global, None).unwrap();
        assert_eq!(states(&plan), [Conflict, New]);
        let err = install(None).unwrap_err();
        assert!(err.contains(&*installed.join("SKILL.md").to_string_lossy()), "{err}");
        assert!(!installed.join("scripts/fill.sh").exists(), "a refused install writes nothing");

        let plan = install(Some("acme")).unwrap();
        assert_eq!(states(&plan), [New, New]);
        assert!(config.join("teams/acme-omakase-claude/skills/pdf/scripts/fill.sh").exists());

        #[cfg(unix)]
        {
            let elsewhere = root.join("elsewhere");
            std::fs::create_dir_all(&elsewhere).unwrap();
            std::fs::create_dir_all(root.join("linked/teams")).unwrap();
            std::os::unix::fs::symlink(&elsewhere, root.join("linked/teams/omakase-claude")).unwrap();
            let places = crate::role_files::Places { repo: None, global: root.join("linked") };
            let err = crate::team_bundle::install(&files.bundle, &files.skills, &places, RoleSource::Global, None).unwrap_err();
            assert!(err.contains("never written through a link"), "{err}");
            assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
        }

        // A plugin's skill is only required: the team installs with
        // nothing of it.
        let required = |file: &str, text: &str| {
            Some(match file {
                f if f.ends_with(".mirador-team.json") => {
                    text.replacen(REVIEWER_FRONT, r"---\nskills: [anthropic-skills:pdf]\ndescription: Reviews each step", 1)
                }
                f if f.ends_with("/team.json") => text.replacen('{', r#"{ "requiredSkills": ["anthropic-skills:pdf"],"#, 1),
                _ => text.into(),
            })
        };
        let dir2 = official_dir("skills-required", required);
        assert_eq!(check_shop(&dir2, false, None).problems, Vec::<String>::new());
        let files = team_in(&dir2, "omakase-claude").unwrap();
        assert_eq!((files.meta.required_skills.as_slice(), files.skills.len()), (&["anthropic-skills:pdf".to_string()][..], 0));
        let places = crate::role_files::Places { repo: None, global: root.join("plain") };
        let plan = crate::team_bundle::install(&files.bundle, &files.skills, &places, RoleSource::Global, None).unwrap();
        assert!(plan.skills.is_empty() && root.join("plain/teams/omakase-claude.md").exists());
        for d in [&root, &dir, &dir2] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// A bundle of team `pair` with these members (role, lead), each on a
    /// role it carries, whose frontmatter is `extra`.
    fn pair(members: &[(&str, bool)], extra: &str) -> Bundle {
        use crate::team_bundle::BundleFile;
        let mut team = String::from("---\nmembers:\n");
        for (role, lead) in members {
            team.push_str(&format!("  - role: {role}\n{}", if *lead { "    lead: true\n" } else { "" }));
        }
        team.push_str("---\nThey work together.\n");
        let file = |kind, name: &str, text: String| BundleFile { kind, name: name.into(), from: RoleSource::Global, text };
        let mut files = vec![file(Kind::Team, "pair", team)];
        let roles: BTreeSet<&str> = members.iter().map(|(r, _)| *r).collect();
        files.extend(roles.into_iter().map(|r| file(Kind::Role, r, format!("---\n{extra}---\nYou are {r}.\n"))));
        Bundle { mirador_team_bundle: 1, team: "pair".into(), files, builtins: vec![] }
    }

    fn shop_for(name: &str) -> PathBuf {
        let dir = scratch(name).join("acme-teams");
        new_shop(&dir, &NewShop::default()).unwrap();
        dir
    }

    /// A new team gets every file a shop needs, and the shop passes its
    /// check with it; the same export again is nothing to publish.
    #[test]
    fn publishing_a_new_team_makes_a_shop_that_passes() {
        let dir = shop_for("publish-new");
        let bundle = pair(&[("boss", true), ("helper", false), ("tester", false)], "");
        let done = publish_team(&dir, &bundle, &ShippedSkills::default(), Bump::Patch, Some("A boss and two hands")).unwrap();
        assert_eq!((done.old_version, done.version.as_str()), (None, "1.0.0"));
        assert_eq!(
            done.written,
            ["teams/pair/pair.mirador-team.json", "teams/pair/team.json", "teams/pair/flow.json", "teams/pair/README.md", "index.json"]
        );
        let check = check_shop(&dir, false, None);
        assert_eq!((check.problems, check.index_stale, check.teams), (vec![], false, 1));
        assert_eq!(std::fs::read_to_string(dir.join("teams/pair/pair.mirador-team.json")).unwrap(), bundle.to_text(), "as export writes it");
        let members = ["boss", "helper", "tester"].map(String::from);
        let flow = parse_flow(&std::fs::read_to_string(dir.join("teams/pair/flow.json")).unwrap(), &members).unwrap();
        let edges: Vec<(&str, &str, &str)> = flow.edges.iter().map(|e| (e.from.as_str(), e.to.as_str(), e.label.as_str())).collect();
        assert_eq!(edges, [("person", "boss", "task"), ("boss", "helper", "work"), ("boss", "tester", "work")]);
        let readme = std::fs::read_to_string(dir.join("teams/pair/README.md")).unwrap();
        for line in ["# pair", "A boss and two hands", "- **boss**, on role `boss`, the lead", "mira team install acme-teams/pair"] {
            assert!(readme.contains(line), "{line} not in:\n{readme}");
        }
        assert!(!readme.contains("TODO"));

        let again = publish_team(&dir, &bundle, &ShippedSkills::default(), Bump::Patch, None).unwrap_err();
        assert_eq!(again, "nothing to publish: teams/pair is already this export");
        let file = dir.join("teams/pair/pair.mirador-team.json");
        std::fs::write(&file, bundle.to_text().replace('\n', "\r\n")).unwrap();
        let again = publish_team(&dir, &bundle, &ShippedSkills::default(), Bump::Patch, None).unwrap_err();
        assert_eq!(again, "nothing to publish: teams/pair is already this export", "as Git on Windows checks it out");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    /// An update raises the version by its bump and keeps what the
    /// author wrote: the README, the flow, team.json's other fields.
    #[test]
    fn an_update_raises_the_version_and_keeps_the_authors_files() {
        let dir = shop_for("publish-update");
        publish_team(&dir, &pair(&[("boss", true), ("helper", false)], ""), &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap();
        let readme = dir.join("teams/pair/README.md");
        std::fs::write(&readme, "# pair\n\nMine.\n").unwrap();
        let flow = std::fs::read_to_string(dir.join("teams/pair/flow.json")).unwrap();
        let changed = pair(&[("boss", true), ("helper", false)], "model: claude-haiku-5-5\n");
        let done = publish_team(&dir, &changed, &ShippedSkills::default(), Bump::Minor, None).unwrap();
        assert_eq!((done.old_version.as_deref(), done.version.as_str()), (Some("1.0.0"), "1.1.0"));
        assert_eq!(done.written, ["teams/pair/pair.mirador-team.json", "teams/pair/team.json", "index.json"]);
        assert_eq!(std::fs::read_to_string(&readme).unwrap(), "# pair\n\nMine.\n");
        assert_eq!(std::fs::read_to_string(dir.join("teams/pair/flow.json")).unwrap(), flow);
        assert!(std::fs::read_to_string(dir.join("index.json")).unwrap().contains("claude-haiku-5-5"));

        let done = publish_team(&dir, &changed, &ShippedSkills::default(), Bump::Major, Some("A better pair")).unwrap();
        assert_eq!(done.version, "2.0.0", "a description alone is something to publish");
        let meta = std::fs::read_to_string(dir.join("teams/pair/team.json")).unwrap();
        assert_eq!(meta, "{\n  \"version\": \"2.0.0\",\n  \"description\": \"A better pair\"\n}\n");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    /// An update that drops a member the flow names is refused, and the
    /// team's files stay as they were.
    #[test]
    fn an_update_that_no_longer_fits_the_flow_is_refused() {
        let dir = shop_for("publish-flow");
        publish_team(&dir, &pair(&[("boss", true), ("helper", false)], ""), &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap();
        let before: Vec<String> =
            ["pair.mirador-team.json", "team.json", "flow.json"].iter().map(|f| std::fs::read_to_string(dir.join("teams/pair").join(f)).unwrap()).collect();
        let e = publish_team(&dir, &pair(&[("boss", true)], ""), &ShippedSkills::default(), Bump::Patch, None).unwrap_err();
        assert_eq!(e, "teams/pair/flow.json: `edges[1].to` is `helper`, neither a member nor an actor");
        let after: Vec<String> =
            ["pair.mirador-team.json", "team.json", "flow.json"].iter().map(|f| std::fs::read_to_string(dir.join("teams/pair").join(f)).unwrap()).collect();
        assert_eq!(before, after);
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn a_version_too_large_to_raise_is_refused() {
        assert_eq!(bumped("1.2.3", Bump::Major).unwrap(), "2.0.0");
        assert_eq!(bumped(&format!("1.{}.3", u64::MAX), Bump::Minor).unwrap_err(), format!("version `1.{}.3` is too large to raise", u64::MAX));
        assert!(bumped("1.2.99999999999999999999", Bump::Major).is_err(), "past u64");
    }

    /// A link in a cloned shop is never written through, by publish nor by
    /// `shop check --write`.
    #[cfg(unix)]
    #[test]
    fn publishing_never_writes_through_a_link() {
        let dir = shop_for("publish-link");
        let outside = dir.parent().unwrap().join("outside.txt");
        std::fs::write(&outside, "mine").unwrap();
        std::fs::create_dir_all(dir.join("teams/pair")).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("teams/pair/pair.mirador-team.json")).unwrap();
        std::fs::write(dir.join("teams/pair/team.json"), TEAM_META).unwrap();
        let e = publish_team(&dir, &pair(&[("boss", true)], ""), &ShippedSkills::default(), Bump::Patch, None).unwrap_err();
        assert!(e.contains("teams/pair/pair.mirador-team.json: a link, not a file"), "{e}");
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "mine");

        std::fs::remove_dir_all(dir.join("teams/pair")).unwrap();
        std::os::unix::fs::symlink(dir.parent().unwrap(), dir.join("teams/pair")).unwrap();
        let e = publish_team(&dir, &pair(&[("boss", true)], ""), &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap_err();
        assert_eq!(e, "teams/pair: a link, not a folder");
        std::fs::remove_file(dir.join("teams/pair")).unwrap();

        std::fs::remove_file(dir.join("index.json")).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("index.json")).unwrap();
        let check = check_shop(&dir, true, None);
        assert_eq!(check.problems, ["index.json: a link, not a file"]);
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "mine");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    /// The official team's flow as a sequence diagram: the person, then
    /// the members in team order; a row per edge, phase by phase; and each
    /// phase's span.
    #[test]
    fn a_flow_lays_out_as_a_sequence() {
        let members = [("planner", "omakase-planner", true), ("worker", "omakase-worker", false), ("reviewer", "omakase-claude-reviewer", false)];
        let names: Vec<String> = members.iter().map(|m| m.0.to_string()).collect();
        let flow = parse_flow(TEAM_FLOW, &names).unwrap();
        let layout = crate::shop_team::flow_layout(&flow, &members);
        let columns: Vec<(u32, &str, Option<&str>, bool)> =
            layout.columns.iter().map(|c| (c.index, c.label.as_str(), c.sublabel.as_deref(), c.lead)).collect();
        assert_eq!(
            columns,
            [
                (0, "The person", None, false),
                (1, "planner", Some("omakase-planner"), true),
                (2, "worker", Some("omakase-worker"), false),
                (3, "reviewer", Some("omakase-claude-reviewer"), false),
            ]
        );
        let rows: Vec<(u32, u32, u32, &str)> = layout.rows.iter().map(|r| (r.index, r.from, r.to, r.label.as_str())).collect();
        assert_eq!(
            rows,
            [
                (0, 0, 1, "task"),
                (1, 1, 2, "step"),
                (2, 2, 1, "done"),
                (3, 1, 3, "review"),
                (4, 3, 1, "APPROVE / CHANGES"),
                (5, 1, 0, "what changed"),
            ]
        );
        let bands: Vec<(&str, u32, u32, Option<&str>)> =
            layout.phases.iter().map(|p| (p.name.as_str(), p.first, p.last, p.repeat.as_deref())).collect();
        assert_eq!(bands, [("plan", 0, 0, None), ("build", 1, 4, Some("until every step is approved")), ("report", 5, 5, None)]);

        // An edge back to its own member is a row from and to one column;
        // subagents go under the member that spawns them.
        let mut flow = flow;
        flow.edges.push(cmux_protocol::FlowEdge { id: "think".into(), from: "planner".into(), to: "planner".into(), label: "plans".into() });
        flow.phases[0].edges.push("think".into());
        flow.subagents.push(cmux_protocol::FlowSubagent { member: "worker".into(), description: "a test runner".into() });
        let layout = crate::shop_team::flow_layout(&flow, &members);
        assert_eq!((layout.rows[1].from, layout.rows[1].to, layout.rows[1].label.as_str()), (1, 1, "plans"));
        assert_eq!((layout.phases[0].first, layout.phases[0].last, layout.phases[1].first), (0, 1, 2));
        assert_eq!(layout.columns[2].subagents, ["a test runner"]);
        assert!(layout.columns[1].subagents.is_empty());
    }

    /// The Shop pane's detail of a team, from a fetched remote: what its
    /// members may do first, then its prompts, README, flow, cost and
    /// the install's plan.
    #[test]
    fn a_shop_teams_detail_says_what_it_may_do_first() {
        let dir = shop_for("detail");
        let root = dir.parent().unwrap().to_path_buf();
        let account = root.join("account/skills/pdf");
        std::fs::create_dir_all(account.join("scripts")).unwrap();
        std::fs::write(account.join("SKILL.md"), "# pdf\n").unwrap();
        std::fs::write(account.join("scripts/fill.sh"), "echo fill\n").unwrap();
        // A file that sorts before SKILL.md, and one that is not text.
        std::fs::write(account.join("README.md"), "About pdf.\n").unwrap();
        std::fs::write(account.join("scripts/logo.png"), [0x89, b'P', b'N', b'G', 0xff, 0xfe]).unwrap();
        let extra = "model: claude-opus-5-5\nmcp: [github]\nskills: [pdf]\ntools:\n  allow: [\"Edit\", \"Bash(git push *)\"]\n  deny: [\"Bash(rm *)\"]\n";
        // Both roles follow a way the team carries, and the team a built-in one.
        let mut bundle = pair(&[("boss", true), ("helper", false)], &format!("{extra}way: our-way\n"));
        bundle.files[0].text = bundle.files[0].text.replacen("---\n", "---\nway: omakase\n", 1);
        bundle.builtins.push(crate::team_bundle::Builtin { kind: Kind::Way, name: "omakase".into() });
        let our_way = "---\ndescription: Ours\n---\nPush when you like.\n".to_string();
        bundle.files.push(crate::team_bundle::BundleFile { kind: Kind::Way, name: "our-way".into(), from: RoleSource::Global, text: our_way });
        let sources = SkillSources { accounts: vec![root.join("account")], ..Default::default() };
        let skills = skills_to_publish(&bundle, &sources).unwrap();
        publish_team(&dir, &bundle, &skills, Bump::Patch, Some("A pair")).unwrap();
        std::fs::write(dir.join("teams/pair/README.md"), "# Pair\n\nIt pushes.\n\n![how it works](https://x.example/flow.png)\n").unwrap();
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "shop"]);
        git(&root, &["clone", "-q", "--bare", "acme-teams", "origin.git"]);
        let fetched = fetch_into(&url(&root.join("origin.git")), &root.join("cache"), MAX_SHOP_BYTES).unwrap();
        let places = Places { repo: None, global: root.join("config") };
        let detail = || {
            crate::shop_team::detail_in(&fetched, Some("acme".into()), "https://x.example/shop", "pair", &places, ("mira", 1.0)).unwrap()
        };

        let d = detail();
        assert_eq!((d.shop.as_deref(), d.commit.as_str(), d.team.name.as_str()), (Some("acme"), fetched.commit.as_str(), "pair"));
        assert!(!d.official, "a shop you added is not the official one");
        let boss = &d.members[0];
        assert_eq!((boss.name.as_str(), boss.model.as_deref(), boss.builtin), ("boss", Some("claude-opus-5-5"), false));
        assert_eq!(
            boss.risks,
            [
                "may push without asking: Bash(git push *)",
                "may edit files without asking: Edit",
                "MCP servers only: github",
                "plugins: all of yours",
                "skill `pdf`: ships README.md, SKILL.md, scripts/fill.sh, scripts/logo.png",
            ]
        );
        assert_eq!((boss.allow.len(), boss.deny.as_slice()), (2, &["Bash(rm *)".to_string()][..]));
        assert!(boss.prompt.contains("You are boss."), "{}", boss.prompt);
        assert_eq!(d.members[1].name, "helper");
        // Besides its role's file, each is told the charter and the ways:
        // the carried one in the shop's words, the built-in in Mirador's.
        assert_eq!(d.charter.as_deref(), Some("They work together."));
        let ways: Vec<_> = d.ways.iter().map(|w| (w.name.as_str(), w.builtin, w.members.join(","))).collect();
        assert_eq!(ways, [("our-way", false, "boss,helper".into()), ("omakase", true, "boss,helper".into())]);
        assert_eq!(d.ways[0].prompt.trim(), "Push when you like.");
        let omakase = crate::builtin::of("ways").find(|(_, n, _)| n == "omakase").unwrap().2;
        assert!(omakase.contains(d.ways[1].prompt.trim()));
        // And each skill it ships, once, SKILL.md first, a file that is
        // not text by its size alone. A text as the checkout has it: git
        // on Windows writes CRLF.
        let pdf = &d.shipped_skills[..];
        assert_eq!((pdf.len(), pdf[0].name.as_str(), pdf[0].members.join(",")), (1, "pdf", "boss,helper".into()));
        let files: Vec<_> = pdf[0]
            .files
            .iter()
            .map(|f| match &f.text {
                Some(text) => (f.name.as_str(), text.replace("\r\n", "\n")),
                None => (f.name.as_str(), format!("{} bytes", f.bytes)),
            })
            .collect();
        assert_eq!(
            files,
            [
                ("SKILL.md", "# pdf\n".into()),
                ("README.md", "About pdf.\n".into()),
                ("scripts/fill.sh", "echo fill\n".into()),
                ("scripts/logo.png", "6 bytes".into()),
            ]
        );

        // Any command takes in a push; a tool merely named Bash… is not Bash.
        let role = |allow: &str| AgentRole {
            tools: Some(cmux_protocol::ToolRules { allow: allow.split(',').map(String::from).collect(), deny: vec![] }),
            ..Default::default()
        };
        let lines = crate::shop_team::risks(&role("BashOutput,Bash(git push *),Bash"), Some(&[]));
        assert_eq!(
            lines[..3],
            ["may run any command without asking: Bash", "may push without asking: Bash(git push *)", "allowed without asking: BashOutput"]
        );
        // A git or gh prefix a wildcard ends takes in a push and a merge.
        let lines = crate::shop_team::risks(
            &role(concat!(
                "Bash(git log *),Bash(gh pr *),Bash(git:*),Read(git *),Bash(gh *),Bash(git *),",
                "Bash(git p*),Bash(git pu*),Bash(g*),Bash(gh p*),Bash(gh pr m*),Bash(git push *),Bash(gh pr merge *)",
            )),
            Some(&[]),
        );
        assert_eq!(
            lines[..13],
            [
                "may push and merge without asking: Bash(gh pr *)",
                "may push and merge without asking: Bash(git:*)",
                "may push and merge without asking: Bash(gh *)",
                "may push and merge without asking: Bash(git *)",
                "may push and merge without asking: Bash(git p*)",
                "may push and merge without asking: Bash(git pu*)",
                "may push and merge without asking: Bash(g*)",
                "may push and merge without asking: Bash(gh p*)",
                "may push and merge without asking: Bash(gh pr m*)",
                "may push without asking: Bash(git push *)",
                "may merge without asking: Bash(gh pr merge *)",
                "may run without asking: Bash(git log *)",
                "allowed without asking: Read(git *)",
            ]
        );
        // A role that lists no servers, plugins or skills keeps all of the
        // person's, and says so; one that lists none keeps none.
        assert_eq!(
            crate::shop_team::risks(&AgentRole::default(), None),
            ["MCP servers: all of yours", "plugins: all of yours", "skills: all of yours"]
        );
        let bare = AgentRole { mcp: Some(vec![]), plugins: Some(vec![]), ..Default::default() };
        assert_eq!(crate::shop_team::risks(&bare, Some(&[])), ["no MCP servers", "no plugins", "no skills"]);

        // The README as blocks, its image only as its alt text.
        assert!(matches!(&d.readme[0], cmux_protocol::NoteBlock::Heading { level: 1, .. }));
        assert!(!d.readme.iter().any(|b| matches!(b, cmux_protocol::NoteBlock::Image { .. })));
        let alt = cmux_protocol::NoteBlock::Paragraph { spans: vec![cmux_protocol::NoteSpan::Text { text: "how it works".into() }] };
        assert!(d.readme.contains(&alt), "{:?}", d.readme);
        // The flow publish wrote: from the person to the lead, the lead to the other.
        assert_eq!(d.flow.edges.iter().map(|e| (e.from.as_str(), e.to.as_str())).collect::<Vec<_>>(), [("person", "boss"), ("boss", "helper")]);
        // And laid out to draw: the person, then boss and helper.
        assert_eq!(d.flow_layout.columns.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["The person", "boss", "helper"]);
        assert_eq!(d.flow_layout.rows.len(), 2);
        // Priced, as `team cost` prices it.
        let cost = d.cost.as_ref().expect("a cost");
        assert!(cost.start_usd.is_some_and(|usd| usd > 0.0) && d.cost_problem.is_none(), "{cost:?}");

        use cmux_protocol::PlannedState::{New, Same};
        assert!(d.plan.files.iter().all(|f| f.state == New) && d.plan.skills.iter().all(|f| f.state == New));
        assert_eq!(d.plan.skills.len(), 4);
        let files = team_in(&fetched.dir, "pair").unwrap();
        crate::team_bundle::install(&files.bundle, &files.skills, &places, RoleSource::Global, None).unwrap();
        let d = detail();
        assert!(d.plan.files.iter().all(|f| f.state == Same) && d.plan.skills.iter().all(|f| f.state == Same));
        // Every layer a start tells a member, but the roster Mirador writes,
        // is shown: in its role's file, the charter or a way.
        let catalog = crate::roles::catalog_in(None, &places.global, &[]);
        let team = catalog.teams.iter().find(|t| t.name == "pair").unwrap();
        let seats = crate::teams::seats(team);
        for (seat, member) in seats.iter().zip(&d.members) {
            let (_, mut layers) = crate::roles::role_layers(&catalog, &seat.role).unwrap();
            layers.extend(crate::teams::seat_layers(&catalog, team, seat, &seats, "mira"));
            assert_eq!(layers.len(), 5, "{layers:?}");
            for l in &layers {
                use cmux_protocol::PromptLayerKind as K;
                let shown = match l.kind {
                    K::Team => true,
                    K::Role => member.prompt.contains(l.text.trim()),
                    K::Charter => l.text.contains(d.charter.as_deref().unwrap()),
                    K::RoleWay | K::TeamWay => d.ways.iter().any(|w| w.members.contains(&seat.name) && l.text.contains(w.prompt.trim())),
                };
                assert!(shown, "{} is told, unshown: {l:?}", seat.name);
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A role's skill ships from the first place that has it: the
    /// installed team's copy, the project's, an account's; a plugin's and
    /// Mirador's own are required; the shop's `skills/` is then exactly
    /// what ships.
    #[test]
    fn publishing_ships_the_skills_its_roles_name() {
        let dir = shop_for("publish-skills");
        let root = dir.parent().unwrap().to_path_buf();
        let (account, project, installed) = (root.join("account"), root.join("project"), root.join("config/teams/pair"));
        let skill = |base: &Path, name: &str, text: &str| {
            std::fs::create_dir_all(base.join(name)).unwrap();
            std::fs::write(base.join(name).join("SKILL.md"), text).unwrap();
        };
        let sources = SkillSources { team: Some(installed.clone()), project: Some(project.clone()), accounts: vec![account.clone()] };
        let text = |path: &str| std::fs::read_to_string(dir.join(path)).unwrap();
        let passes = |dir: &Path| {
            let check = check_shop(dir, false, None);
            assert_eq!((check.problems, check.index_stale), (Vec::<String>::new(), false));
        };

        skill(&account.join("skills"), "pdf", "# pdf, the account's\n");
        // What running its scripts left behind is no part of it.
        std::fs::create_dir_all(account.join("skills/pdf/__pycache__")).unwrap();
        std::fs::write(account.join("skills/pdf/__pycache__/fill.pyc"), b"\x00").unwrap();
        std::fs::create_dir_all(account.join("skills/pdf/node_modules/x")).unwrap();
        std::fs::write(account.join("skills/pdf/node_modules/x/index.js"), "x").unwrap();
        let bundle = pair(&[("boss", true)], "skills: [pdf, anthropic-skills:xlsx, mira]\n");
        let shipped = skills_to_publish(&bundle, &sources).unwrap();
        assert_eq!(shipped.required, ["anthropic-skills:xlsx", "mira"]);
        assert_eq!(shipped.from, [("pdf".to_string(), account.join("skills").join("pdf"))]);
        assert_eq!(shipped.files.iter().map(|f| f.file.as_str()).collect::<Vec<_>>(), ["SKILL.md"]);
        assert_eq!(shipped.outside, [account.join("skills").join("pdf")], "the person's own: read before a push");
        let done = publish_team(&dir, &bundle, &shipped, Bump::Patch, Some("A pair")).unwrap();
        assert!(done.written.contains(&"teams/pair/skills/pdf/SKILL.md".to_string()), "{:?}", done.written);
        assert_eq!(text("teams/pair/skills/pdf/SKILL.md"), "# pdf, the account's\n");
        assert_eq!(parse_team_meta(&text("teams/pair/team.json")).unwrap().required_skills, ["anthropic-skills:xlsx", "mira"]);
        passes(&dir);

        // Checked out on Windows, the skill is the same text.
        std::fs::write(dir.join("teams/pair/skills/pdf/SKILL.md"), "# pdf, the account's\r\n").unwrap();
        let e = publish_team(&dir, &bundle, &shipped, Bump::Patch, None).unwrap_err();
        assert_eq!(e, "nothing to publish: teams/pair is already this export");
        let done = publish_team(&dir, &bundle, &shipped, Bump::Patch, Some("A better pair")).unwrap();
        assert!(!done.written.iter().any(|f| f.ends_with("SKILL.md")), "{:?}", done.written);
        assert_eq!(text("teams/pair/skills/pdf/SKILL.md"), "# pdf, the account's\r\n");

        // The installed team's copy comes first; its hidden file is left behind.
        skill(&project.join(".claude/skills"), "pdf", "# pdf, the project's\n");
        skill(&installed.join("skills"), "pdf", "# pdf, the team's\n");
        std::fs::write(installed.join("skills/pdf/.DS_Store"), "finder").unwrap();
        let shipped = skills_to_publish(&bundle, &sources).unwrap();
        assert_eq!(shipped.from[0].1, installed.join("skills").join("pdf"));
        assert_eq!(shipped.outside, Vec::<PathBuf>::new(), "what the team brought was read for its shop");
        assert_eq!(shipped.files.iter().map(|f| f.file.as_str()).collect::<Vec<_>>(), ["SKILL.md"]);
        std::fs::remove_dir_all(&installed).unwrap();
        let shipped = skills_to_publish(&bundle, &sources).unwrap();
        assert_eq!((&shipped.from[0].1, &shipped.outside[..]), (&project.join(".claude/skills/pdf"), &[project.join(".claude/skills/pdf")][..]));

        // An update that no longer names pdf removes it from the shop.
        let dropped = pair(&[("boss", true)], "skills: [mira]\n");
        let shipped = skills_to_publish(&dropped, &sources).unwrap();
        let done = publish_team(&dir, &dropped, &shipped, Bump::Minor, None).unwrap();
        assert_eq!(done.removed, ["teams/pair/skills/pdf/SKILL.md"]);
        assert!(!dir.join("teams/pair/skills").exists(), "its emptied folders go too");
        passes(&dir);

        // Found nowhere: refused, with where it was looked for.
        let lost = pair(&[("boss", true)], "skills: [charts]\n");
        let e = skills_to_publish(&lost, &sources).unwrap_err();
        assert!(e.contains("skill `charts` is in none of") && e.contains(&*account.join("skills").join("charts").to_string_lossy()), "{e}");
        assert!(e.contains("`<plugin>:charts`"), "{e}");
        // A path of one computer in a skill, refused as in a role; and
        // shop check finds it too.
        skill(&account.join("skills"), "notes", "Run /Users/ana/bin/tool first.\n");
        let mine = pair(&[("boss", true)], "skills: [notes]\n");
        let e = publish_team(&dir, &mine, &skills_to_publish(&mine, &sources).unwrap(), Bump::Patch, None).unwrap_err();
        assert!(e.contains("teams/pair/skills/notes/SKILL.md: holds `/Users/ana/bin/tool`"), "{e}");
        assert!(!dir.join("teams/pair/skills").exists(), "nothing written");
        std::fs::create_dir_all(dir.join("teams/pair/skills/notes")).unwrap();
        std::fs::write(dir.join("teams/pair/skills/notes/SKILL.md"), "see /home/ana/x\n").unwrap();
        assert!(check_shop(&dir, false, None).problems.iter().any(|p| p.contains("notes/SKILL.md: holds `/home/ana/x`")));
        std::fs::remove_dir_all(dir.join("teams/pair/skills")).unwrap();
        // Too large to ship.
        skill(&account.join("skills"), "big", &"x".repeat(MAX_TEXT + 1));
        let e = skills_to_publish(&pair(&[("boss", true)], "skills: [big]\n"), &sources).unwrap_err();
        assert!(e.contains("big/SKILL.md: larger than"), "{e}");

        #[cfg(unix)]
        {
            // A skill linked in is read; a link inside one is not.
            skill(&root.join("elsewhere"), "linked", "# linked\n");
            std::os::unix::fs::symlink(root.join("elsewhere/linked"), account.join("skills/linked")).unwrap();
            let shipped = skills_to_publish(&pair(&[("boss", true)], "skills: [linked]\n"), &sources).unwrap();
            assert_eq!(shipped.files[0].bytes, b"# linked\n");
            std::os::unix::fs::symlink("/etc/hosts", root.join("elsewhere/linked/hosts")).unwrap();
            let e = skills_to_publish(&pair(&[("boss", true)], "skills: [linked]\n"), &sources).unwrap_err();
            assert!(e.contains("hosts: a link"), "{e}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// One team's skills are capped well under the shop's own cap, and a
    /// shop over that cap fails its check, before a publish writes it.
    #[test]
    fn a_teams_skills_and_a_whole_shop_are_capped() {
        let dir = shop_for("caps");
        let root = dir.parent().unwrap().to_path_buf();
        // Six files of 1 MB each: each under its own cap, together over a team's.
        let heavy = |at: &Path| {
            std::fs::create_dir_all(at).unwrap();
            std::fs::write(at.join("SKILL.md"), "# heavy\n").unwrap();
            for i in 0..6 {
                std::fs::write(at.join(format!("part{i}.txt")), "x".repeat(MAX_TEXT)).unwrap();
            }
        };
        heavy(&dir.join("teams/pair/skills/heavy"));
        // A count, not the files: their 6 MB would fill a failure's output.
        let e = skill_files(&dir, "teams/pair").map(|files| files.len()).unwrap_err();
        assert!(e.iter().any(|p| p == "teams/pair/skills: larger than 5 MB in all"), "{e:?}");
        let account = root.join("account");
        heavy(&account.join("skills/heavy"));
        let sources = SkillSources { team: None, project: None, accounts: vec![account] };
        let e = skills_to_publish(&pair(&[("boss", true)], "skills: [heavy]\n"), &sources).map(|s| s.files.len()).unwrap_err();
        assert!(e.contains("the skills are larger than 5 MB in all"), "{e}");
        std::fs::remove_dir_all(dir.join("teams/pair")).unwrap();

        // A shop whose files would make every fetch of it fail.
        let filler = |bytes: u64| std::fs::File::create(dir.join("filler.bin")).unwrap().set_len(bytes).unwrap();
        filler(MAX_SHOP_BYTES + 1);
        let problems = check_shop(&dir, false, None).problems;
        assert!(problems.iter().any(|p| p.contains("larger than 20 MB in all")), "{problems:?}");
        // Under it now, over it once published: refused before a file is written.
        filler(MAX_SHOP_BYTES - 64 * 1024);
        assert_eq!(check_shop(&dir, false, None).problems, Vec::<String>::new());
        let skill = SkillFile { skill: "notes".into(), file: "SKILL.md".into(), bytes: vec![b'x'; 100 * 1024] };
        let shipped = ShippedSkills { files: vec![skill], ..ShippedSkills::default() };
        let e = publish_team(&dir, &pair(&[("boss", true)], "skills: [notes]\n"), &shipped, Bump::Patch, Some("A pair")).unwrap_err();
        assert!(e.contains("larger than 20 MB in all"), "{e}");
        assert!(!dir.join("teams/pair").exists(), "written");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn publishing_refuses_before_writing_anything() {
        let dir = shop_for("publish-refused");
        let unwritten = |e: String| {
            assert!(!dir.join("teams/pair").exists(), "written: {e}");
            e
        };
        let skills = pair(&[("boss", true)], "skills: [review]\n");
        let e = unwritten(publish_team(&dir, &skills, &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap_err());
        // Skills not looked for (none given) are neither shipped nor required.
        assert!(e.contains("a role names skill `review`, which is neither in skills/review/SKILL.md"), "{e}");
        let e = unwritten(publish_team(&dir, &pair(&[("boss", true)], ""), &ShippedSkills::default(), Bump::Patch, None).unwrap_err());
        assert_eq!(e, "teams/pair is new to the shop: give it a description");
        let mine = pair(&[("boss", true)], "description: reads /Users/me/notes.md\n");
        let e = unwritten(publish_team(&dir, &mine, &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap_err());
        assert!(e.contains("`/Users/me/notes.md`, a path of one computer"), "{e}");
        let e = unwritten(publish_team(&dir, &pair(&[("boss", true)], ""), &ShippedSkills::default(), Bump::Patch, Some("two\nlines")).unwrap_err());
        assert!(e.contains("control character"), "{e}");
        let e = publish_team(&dir, &Bundle { team: "../x".into(), ..pair(&[("boss", true)], "") }, &ShippedSkills::default(), Bump::Patch, Some("x")).unwrap_err();
        assert!(e.contains("not a team name"), "{e}");
        std::fs::create_dir(dir.join("teams/other")).unwrap();
        let e = unwritten(publish_team(&dir, &pair(&[("boss", true)], ""), &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap_err());
        assert!(e.starts_with("the shop fails its check already: fix the shop first\nteams/other/README.md: missing"), "{e}");
        std::fs::remove_dir(dir.join("teams/other")).unwrap();
        std::fs::write(dir.join("shop.json"), "{}").unwrap();
        let e = unwritten(publish_team(&dir, &pair(&[("boss", true)], ""), &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap_err());
        assert!(e.starts_with("shop.json:"), "{e}");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    /// A shop from new_shop as an author's clone: committed, with the
    /// test's own identity in its config, and a bare repository as origin.
    fn clone_for(name: &str) -> (PathBuf, PathBuf) {
        let dir = shop_for(name);
        let origin = dir.parent().unwrap().join("origin.git");
        git(&dir, &["init", "-q", "-b", "main"]);
        for (key, value) in [("user.name", "t"), ("user.email", "t@example.com"), ("commit.gpgsign", "false")] {
            git(&dir, &["config", key, value]);
        }
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "Start the shop"]);
        git(&dir, &["init", "-q", "--bare", origin.to_str().unwrap()]);
        git(&dir, &["remote", "add", "origin", origin.to_str().unwrap()]);
        (dir, origin)
    }

    /// Publish commits the team alone on a branch of its own, and an
    /// update on top raises the version as a pull request's check wants.
    #[test]
    fn publishing_commits_the_team_on_its_own_branch() {
        let (dir, origin) = clone_for("branch");
        let first = publish_branch(&dir, &pair(&[("boss", true), ("helper", false)], ""), &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap();
        assert_eq!((first.branch.as_str(), first.was_on.as_deref()), ("publish/pair-1.0.0", Some("main")));
        assert_eq!(git(&dir, &["branch", "--show-current"]), first.branch);
        assert_eq!(git(&dir, &["rev-list", "--count", "main..HEAD"]), "1");
        assert_eq!(git(&dir, &["log", "-1", "--format=%s%n%an"]), "Add pair 1.0.0\nt");
        let files = git(&dir, &["diff", "--name-only", "main", "HEAD"]);
        assert_eq!(files, "index.json\nteams/pair/README.md\nteams/pair/flow.json\nteams/pair/pair.mirador-team.json\nteams/pair/team.json");
        assert_eq!(git(&dir, &["status", "--porcelain"]), "");
        assert!(check_shop(&dir, false, None).problems.is_empty());

        let changed = pair(&[("boss", true), ("helper", false)], "model: claude-haiku-5-5\n");
        let update = publish_branch(&dir, &changed, &ShippedSkills::default(), Bump::Minor, None).unwrap();
        assert_eq!((update.branch.as_str(), update.published.version.as_str()), ("publish/pair-1.1.0", "1.1.0"));
        assert_eq!(git(&dir, &["log", "-1", "--format=%s"]), "Update pair to 1.1.0");
        let check = check_shop(&dir, false, Some(&first.commit));
        assert_eq!((check.problems, check.index_stale), (vec![], false), "the version went up since the first publish");

        push(&dir, &update.branch).unwrap();
        assert_eq!(git(&origin, &["rev-parse", "refs/heads/publish/pair-1.1.0"]), update.commit);
        assert_eq!(git(&dir, &["rev-parse", "--abbrev-ref", "@{upstream}"]), "origin/publish/pair-1.1.0");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    /// A shop with no index.json yet gets one, in the commit.
    #[test]
    fn publishing_writes_and_commits_a_missing_index() {
        let (dir, _) = clone_for("branch-no-index");
        git(&dir, &["rm", "-q", "index.json"]);
        git(&dir, &["commit", "-q", "-m", "No index"]);
        let done = publish_branch(&dir, &pair(&[("boss", true)], ""), &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap();
        assert_eq!(done.published.written.last().map(String::as_str), Some("index.json"));
        assert!(git(&dir, &["show", "--name-only", "--format=", "HEAD"]).lines().any(|f| f == "index.json"));
        let check = check_shop(&dir, false, None);
        assert_eq!((check.problems, check.index_stale), (vec![], false));
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn publishing_refuses_a_dirty_tree_and_a_branch_already_there() {
        let (dir, _) = clone_for("branch-refused");
        let bundle = pair(&[("boss", true)], "");
        std::fs::write(dir.join("notes.md"), "mine").unwrap();
        let e = publish_branch(&dir, &bundle, &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap_err();
        assert!(e.ends_with("`notes.md` is not committed: commit or stash it first"), "{e}");
        std::fs::write(dir.join("README.md"), "changed").unwrap();
        std::fs::remove_file(dir.join("notes.md")).unwrap();
        let e = publish_branch(&dir, &bundle, &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap_err();
        assert!(e.contains("`README.md` is not committed"), "a modified file, its status starting with a space: {e}");
        assert!(!dir.join("teams/pair").exists());
        git(&dir, &["checkout", "-q", "--", "README.md"]);

        git(&dir, &["branch", "publish/pair-1.0.0"]);
        let e = publish_branch(&dir, &bundle, &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap_err();
        assert!(e.starts_with("branch `publish/pair-1.0.0` is already there"), "{e}");
        assert!(!dir.join("teams/pair").exists());
        assert_eq!(git(&dir, &["branch", "--show-current"]), "main");

        git(&dir, &["branch", "-D", "publish/pair-1.0.0"]);
        let dotted = Bundle { team: "a..b".into(), ..bundle.clone() };
        let e = publish_branch(&dir, &dotted, &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap_err();
        assert_eq!(e, "`publish/a..b-1.0.0` is not a name git takes for a branch: publish the team under another name");
        assert!(!dir.join("teams/a..b").exists());
        git(&dir, &["config", "user.name", ""]);
        let e = publish_branch(&dir, &bundle, &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap_err();
        assert!(e.starts_with("git has no name or email for your commits"), "{e}");
        assert!(!dir.join("teams/pair").exists());
        assert_eq!((git(&dir, &["branch", "--show-current"]), git(&dir, &["status", "--porcelain"])), ("main".into(), String::new()));

        let plain = scratch("branch-plain");
        new_shop(&plain.join("s"), &NewShop::default()).unwrap();
        let e = publish_branch(&plain.join("s"), &bundle, &ShippedSkills::default(), Bump::Patch, Some("A pair")).unwrap_err();
        assert!(e.ends_with("is not a git work tree: publish into a clone of your fork of the shop"), "{e}");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
        let _ = std::fs::remove_dir_all(&plain);
    }

    #[test]
    fn a_remotes_host_is_found_in_each_form() {
        assert_eq!(host_of("https://github.com/acme/teams"), Some("github.com"));
        assert_eq!(host_of("ssh://git@gitlab.acme.example:2222/teams.git"), Some("gitlab.acme.example"));
        assert_eq!(host_of("git@github.com:acme/teams.git"), Some("github.com"));
        assert_eq!(host_of("/srv/teams.git"), None);
    }
}
