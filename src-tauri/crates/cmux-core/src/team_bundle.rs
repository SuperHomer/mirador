//! A team as one file, to hand to someone else: the team's file, the roles
//! its members are, and the ways of working it and those roles follow —
//! each as the exact text of the file it came from, the repository's or
//! the user's.
//!
//! What ships with Mirador is only named, never copied: every Mirador has
//! it already, and a copy would be a file of the same name that replaces
//! the built-in for good, and so never gets its fixes. For the same reason
//! a built-in team is not exported at all. An `agentRoles` entry of
//! mirador.json has no file to copy, so a team using one is refused until
//! the role is moved to a `roles/` file.
//!
//! ```json
//! { "miradorTeamBundle": 1, "team": "squad",
//!   "files": [ { "kind": "team", "name": "squad", "from": "repo", "text": "…" } ],
//!   "builtins": [ { "kind": "role", "name": "omakase-worker" } ] }
//! ```

use std::collections::BTreeSet;

use cmux_protocol::{CatalogKind, CatalogRef, PlannedFile, PlannedSkillFile, PlannedState, RoleCatalog, RoleGrant, RoleSource, TeamImportPlan};
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;

use crate::role_files::{Kind, Places};
use crate::roles::is_name;

/// The bundle format this Mirador writes and reads.
const VERSION: u32 = 1;

/// A bundle bigger than this is not a team: refused, not read.
pub const MAX_TEXT: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bundle {
    pub mirador_team_bundle: u32,
    pub team: String,
    /// The team's file first, then its roles', then its ways', each sorted
    /// by name.
    pub files: Vec<BundleFile>,
    /// What it uses that ships with Mirador.
    pub builtins: Vec<Builtin>,
}

/// One file, as it was on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleFile {
    pub kind: Kind,
    pub name: String,
    /// The repository's or the user's.
    pub from: RoleSource,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Builtin {
    pub kind: Kind,
    pub name: String,
}

/// One file of a skill a shop's team brings in its `skills/` folder.
/// A bundle carries none: skills come only from a shop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillFile {
    pub skill: String,
    /// Within the skill's folder, `/` between its parts: `SKILL.md`,
    /// `scripts/fill.py`.
    pub file: String,
    pub bytes: Vec<u8>,
}

impl Bundle {
    pub fn to_text(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).expect("a bundle serializes");
        text.push('\n');
        text
    }
}

/// The team `team` as `catalog` resolves it, with every role and way of
/// working it needs.
pub fn export(catalog: &RoleCatalog, team: &str) -> Result<Bundle, String> {
    let t = catalog
        .teams
        .iter()
        .find(|t| t.name == team)
        .ok_or_else(|| format!("no team `{team}`: `mira team list` shows the ones here"))?;
    if t.source == RoleSource::Builtin {
        return Err(format!("`{team}` ships with Mirador, so everyone has it already: nothing to export"));
    }
    if let Some(problem) = &t.problem {
        return Err(format!("team `{team}` cannot start ({problem}): fix it before exporting it"));
    }

    let mut files = vec![file(Kind::Team, team, t.source, &t.path)?];
    let mut builtins = Vec::new();
    let mut ways: BTreeSet<&str> = t.way.as_deref().into_iter().collect();
    let role_names: BTreeSet<&str> = t.members.iter().map(|m| m.role.as_str()).collect();
    for name in role_names {
        // The team has no problem, so each of its roles is in the catalog.
        let role = catalog.roles.iter().find(|r| r.name == name).ok_or_else(|| format!("no role `{name}`"))?;
        ways.extend(role.way.as_deref());
        match (role.source, role.path.as_deref()) {
            (RoleSource::Builtin, _) => builtins.push(Builtin { kind: Kind::Role, name: name.into() }),
            (RoleSource::Config, _) | (_, None) => {
                return Err(format!(
                    "role `{name}` is an `agentRoles` entry in mirador.json: move it to a roles/ file to export it"
                ))
            }
            (source, Some(path)) => files.push(file(Kind::Role, name, source, path)?),
        }
    }
    for name in ways {
        let way = catalog.ways.iter().find(|w| w.name == name).ok_or_else(|| format!("no way of working `{name}`"))?;
        match way.source {
            RoleSource::Builtin => builtins.push(Builtin { kind: Kind::Way, name: name.into() }),
            source => files.push(file(Kind::Way, name, source, &way.path)?),
        }
    }
    Ok(Bundle { mirador_team_bundle: VERSION, team: team.into(), files, builtins })
}

fn file(kind: Kind, name: &str, from: RoleSource, path: &str) -> Result<BundleFile, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    Ok(BundleFile { kind, name: name.into(), from, text })
}

/// A bundle from its text. Only its shape is checked here: whether its
/// files parse is for whoever imports it.
pub fn parse(text: &str) -> Result<Bundle, String> {
    if text.len() > MAX_TEXT {
        return Err(format!("larger than {} KB: not a team bundle", MAX_TEXT / 1024));
    }
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("not a team bundle: {e}"))?;
    match value.get("miradorTeamBundle").and_then(|v| v.as_u64()) {
        None => return Err("not a team bundle: it has no `miradorTeamBundle` version".into()),
        Some(v) if v != u64::from(VERSION) => {
            return Err(format!("a version {v} team bundle; this Mirador reads version {VERSION}: update Mirador"))
        }
        Some(_) => {}
    }
    let bundle: Bundle = serde_json::from_value(value).map_err(|e| format!("not a team bundle: {e}"))?;
    if let Some(f) = bundle.files.iter().find(|f| !matches!(f.from, RoleSource::Repo | RoleSource::Global)) {
        return Err(format!("`{}` is not from the repository or yours: a bundle carries only those", f.name));
    }
    Ok(bundle)
}

/// What importing `bundle` into `target`'s place would do: every file
/// checked, and nothing written. With `rename`, each file it carries
/// installs as `<rename>-<name>`, and what refers to one follows it; what
/// refers to a built-in stays. `skills` go in a folder named for the
/// team as installed, beside its file: `teams/<team>/skills/<skill>/`,
/// where nothing that reads `teams/` looks, since it reads only the
/// `.md` files there.
pub fn plan(
    bundle: &Bundle,
    skills: &[SkillFile],
    places: &Places,
    target: RoleSource,
    rename: Option<&str>,
) -> Result<TeamImportPlan, String> {
    prepare(bundle, skills, places, target, rename).map(|(plan, _)| plan)
}

/// Imports `bundle`: writes the files [`plan`] finds new, leaves the ones
/// already there with the same text, and writes nothing if any is there
/// with another text. Skill files are written first, so a team never
/// shows without them.
pub fn install(
    bundle: &Bundle,
    skills: &[SkillFile],
    places: &Places,
    target: RoleSource,
    rename: Option<&str>,
) -> Result<TeamImportPlan, String> {
    let (plan, texts) = prepare(bundle, skills, places, target, rename)?;
    let conflicts: Vec<&str> = plan
        .files
        .iter()
        .map(|f| (f.state, &f.path))
        .chain(plan.skills.iter().map(|f| (f.state, &f.path)))
        .filter(|(state, _)| *state == PlannedState::Conflict)
        .map(|(_, path)| path.as_str())
        .collect();
    if !conflicts.is_empty() {
        return Err(format!(
            "already there with a different text: {} — import with --rename <prefix> to install the team beside them",
            conflicts.join(", ")
        ));
    }
    for (planned, skill) in plan.skills.iter().zip(skills) {
        if planned.state == PlannedState::New {
            write_new(std::path::Path::new(&planned.path), &skill.bytes)?;
        }
    }
    for (file, (kind, text)) in plan.files.iter().zip(&texts) {
        if file.state == PlannedState::New {
            places.save(*kind, target, &file.name, text, true)?;
        }
    }
    Ok(plan)
}

/// The plan, and each planned file's kind and text as it would be written.
fn prepare(
    bundle: &Bundle,
    skills: &[SkillFile],
    places: &Places,
    target: RoleSource,
    rename: Option<&str>,
) -> Result<(TeamImportPlan, Vec<(Kind, String)>), String> {
    if !matches!(target, RoleSource::Repo | RoleSource::Global) {
        return Err("a team installs in the repository or in yours".into());
    }
    if let Some(prefix) = rename.filter(|p| !is_name(p)) {
        return Err(format!("`{prefix}` cannot be a prefix: letters, digits, `-`, `_` and `.`"));
    }
    let installed = |name: &str| rename.map_or_else(|| name.to_string(), |p| format!("{p}-{name}"));
    let bundled = |kind: Kind, name: &str| bundle.files.iter().any(|f| f.kind == kind && f.name == name);

    let mut warnings = Vec::new();
    for (i, f) in bundle.files.iter().enumerate() {
        if !is_name(&f.name) || !is_name(&installed(&f.name)) {
            return Err(format!("`{}` cannot name a {}", f.name, word(f.kind)));
        }
        if bundle.files[..i].iter().any(|g| g.kind == f.kind && g.name == f.name) {
            return Err(format!("the bundle has two {}s called `{}`", word(f.kind), f.name));
        }
        let ignored = crate::role_files::check(f.kind, &f.name, &f.text).map_err(|e| format!("{} `{}`: {e}", word(f.kind), f.name))?;
        warnings.extend(ignored.into_iter().map(|w| format!("{} `{}`: {w}", word(f.kind), f.name)));
    }
    for b in &bundle.builtins {
        let dir = match b.kind {
            Kind::Role => "roles",
            Kind::Way => "ways",
            Kind::Team => return Err(format!("team `{}` ships with Mirador: a bundle never needs it", b.name)),
        };
        if !crate::builtin::of(dir).any(|(_, name, _)| name == b.name) {
            return Err(format!("this Mirador has no built-in {} `{}`: update Mirador to import this team", word(b.kind), b.name));
        }
    }
    let has = |kind: Kind, name: &str| bundled(kind, name) || bundle.builtins.iter().any(|b| b.kind == kind && b.name == name);

    let team_files: Vec<&BundleFile> = bundle.files.iter().filter(|f| f.kind == Kind::Team).collect();
    let [team_file] = team_files[..] else {
        return Err(format!("a bundle carries one team file, this one {}", team_files.len()));
    };
    if team_file.name != bundle.team {
        return Err(format!("the bundle is team `{}`, but its team file is `{}`", bundle.team, team_file.name));
    }
    let (team, _) = crate::teams::parse_team(&team_file.name, std::path::Path::new(""), target, &team_file.text)?;
    let roles: Vec<cmux_protocol::AgentRole> = bundle
        .files
        .iter()
        .filter(|f| f.kind == Kind::Role)
        .map(|f| crate::roles::parse_role(&f.name, &f.text).map(|(r, _)| r))
        .collect::<Result<_, _>>()?;
    if let Some(m) = team.members.iter().find(|m| !has(Kind::Role, &m.role)) {
        return Err(format!("the team's member role `{}` is not in the bundle", m.role));
    }
    for (way, by) in team.way.iter().map(|w| (w, "the team")).chain(roles.iter().filter_map(|r| r.way.as_ref().map(|w| (w, r.name.as_str())))) {
        if !has(Kind::Way, way) {
            return Err(format!("way of working `{way}`, which {by} follows, is not in the bundle"));
        }
    }
    if target == RoleSource::Repo {
        // As `roles::problem_of` refuses them: tools and a Codex profile
        // are the person's to give, never a repository's.
        let giving: Vec<&str> = roles
            .iter()
            .filter(|r| r.profile.is_some() || r.tools.as_ref().is_some_and(|t| !t.allow.is_empty()))
            .map(|r| r.name.as_str())
            .collect();
        if !giving.is_empty() {
            return Err(format!(
                "a repository's role cannot allow tools or pick a Codex profile, and {} do: import the team into yours instead",
                giving.join(", ")
            ));
        }
    }

    let mut files = Vec::new();
    let mut texts = Vec::new();
    for f in &bundle.files {
        let name = installed(&f.name);
        let text = match rename {
            None => f.text.clone(),
            Some(_) => {
                // What a file names that the bundle carries, renamed with it.
                let follow = |v: Option<&mut Value>, kind: Kind| match v {
                    Some(Value::String(s)) if bundled(kind, s.trim()) => {
                        *s = installed(s.trim());
                        true
                    }
                    _ => false,
                };
                let (mut map, body) = crate::roles::front_and_body(&f.text)?;
                let mut changed = follow(map.get_mut("way"), Kind::Way);
                if f.kind == Kind::Team {
                    if let Some(Value::Sequence(members)) = map.get_mut("members") {
                        for m in members.iter_mut() {
                            let was = m.get("role").and_then(Value::as_str).map(|r| r.trim().to_string());
                            if follow(m.get_mut("role"), Kind::Role) {
                                changed = true;
                                // A member is called after its role unless it
                                // has a name, and the charter and the prompts
                                // call it that: it keeps the name it had.
                                let unnamed = m.get("name").and_then(Value::as_str).is_none_or(|n| n.trim().is_empty());
                                if let (true, Some(was), Some(m)) = (unnamed, was, m.as_mapping_mut()) {
                                    m.insert("name".into(), Value::String(was));
                                }
                            }
                        }
                    }
                }
                if changed {
                    let text = crate::roles::write_file(&map, Some(&body))?;
                    crate::role_files::check(f.kind, &name, &text)?;
                    text
                } else {
                    f.text.clone()
                }
            }
        };
        let path = places.path(f.kind, target, &name)?;
        let state = match std::fs::read_to_string(&path) {
            Ok(there) if there == text => PlannedState::Same,
            Ok(_) => PlannedState::Conflict,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => PlannedState::New,
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        if target == RoleSource::Global {
            if let Some(theirs) = places.path(f.kind, RoleSource::Repo, &name).ok().filter(|p| p.exists()) {
                warnings.push(format!(
                    "this repository has its own {} `{name}` ({}), which it uses instead of yours",
                    word(f.kind),
                    theirs.display()
                ));
            }
        }
        files.push(PlannedFile { kind: catalog_kind(f.kind), name, path: path.to_string_lossy().into_owned(), state });
        texts.push((f.kind, text));
    }
    let grants = roles
        .into_iter()
        .map(|r| {
            let (tools_allow, tools_deny) = r.tools.map(|t| (t.allow, t.deny)).unwrap_or_default();
            RoleGrant {
                role: installed(&r.name),
                harness: r.harness,
                model: r.model,
                effort: r.effort,
                profile: r.profile,
                tools_allow,
                tools_deny,
                mira: r.mira,
                mcp: r.mcp,
                plugins: r.plugins,
                skills: r.skills,
            }
        })
        .collect();
    let team_path = places.path(Kind::Team, target, &installed(&bundle.team))?;
    let skill_files = skills
        .iter()
        .map(|f| planned_skill_file(&team_path, &installed(&bundle.team), f))
        .collect::<Result<_, _>>()?;
    let builtins = bundle.builtins.iter().map(|b| CatalogRef { kind: catalog_kind(b.kind), name: b.name.clone() }).collect();
    let plan =
        TeamImportPlan { team: installed(&bundle.team), target, files, skills: skill_files, builtins, grants, warnings };
    Ok((plan, texts))
}

/// Where `f` of team `team`, whose file is at `team_path`, installs, and
/// what it finds there. Refused when the way there is a link, or a file
/// where a folder goes: writing through a link would change whatever it
/// points at.
fn planned_skill_file(team_path: &std::path::Path, team: &str, f: &SkillFile) -> Result<PlannedSkillFile, String> {
    let parts: Vec<&str> = f.file.split('/').collect();
    if !is_name(&f.skill) || !parts.iter().all(|p| is_name(p)) {
        return Err(format!("skill `{}`: `{}` cannot name a file of a skill", f.skill, f.file));
    }
    let mut path = team_path.with_file_name(team);
    let mut ways = vec![path.clone()];
    for part in ["skills", f.skill.as_str()].into_iter().chain(parts) {
        path.push(part);
        ways.push(path.clone());
    }
    let last = ways.len() - 1;
    for (i, way) in ways.iter().enumerate() {
        let Ok(meta) = std::fs::symlink_metadata(way) else { break };
        let fits = if i == last { meta.is_file() } else { meta.is_dir() };
        if meta.file_type().is_symlink() || !fits {
            let what = if i == last { "file" } else { "folder" };
            return Err(format!("{}: not a {what}, and a skill is never written through a link", way.display()));
        }
    }
    let state = match std::fs::read(&path) {
        Ok(there) if there == f.bytes => PlannedState::Same,
        Ok(_) => PlannedState::Conflict,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => PlannedState::New,
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    Ok(PlannedSkillFile { skill: f.skill.clone(), file: f.file.clone(), path: path.to_string_lossy().into_owned(), state })
}

/// Writes `bytes` to `path`, a file not there yet: if something has been
/// put there since the plan, a link most of all, it is refused.
fn write_new(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let dir = path.parent().expect("a file in a folder");
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|e| format!("{}: {e}", path.display()))
}

pub(crate) fn word(kind: Kind) -> &'static str {
    match kind {
        Kind::Role => "role",
        Kind::Way => "way of working",
        Kind::Team => "team",
    }
}

fn catalog_kind(kind: Kind) -> CatalogKind {
    match kind {
        Kind::Role => CatalogKind::Role,
        Kind::Way => CatalogKind::Way,
        Kind::Team => CatalogKind::Team,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cmux_protocol::{AgentRole, Harness};
    use std::path::PathBuf;

    fn dirs(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("mira-team-bundle-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (repo, global) = (root.join("repo/.mirador"), root.join("config"));
        for d in ["roles", "ways", "teams"] {
            std::fs::create_dir_all(repo.join(d)).unwrap();
            std::fs::create_dir_all(global.join(d)).unwrap();
        }
        (root, repo, global)
    }

    const TEAM: &str = "---\nway: team-way\nmembers:\n  - role: dev\n    lead: true\n  - role: omakase-worker\n  - role: dev\n    name: tester\n---\nThe charter.\n";
    const DEV: &str = "---\nmodel: haiku\nway: dev-way\n---\nYou write code.\n";

    #[test]
    fn exports_the_files_a_team_needs_and_names_the_built_ins() {
        let (root, repo, global) = dirs("export");
        std::fs::write(repo.join("teams/squad.md"), TEAM).unwrap();
        std::fs::write(global.join("roles/dev.md"), DEV).unwrap();
        std::fs::write(repo.join("ways/team-way.md"), "Small steps.\n").unwrap();
        std::fs::write(global.join("ways/dev-way.md"), "Tests first.  \n").unwrap();
        // Not used by the team: not exported.
        std::fs::write(global.join("roles/other.md"), "Other.\n").unwrap();
        let catalog = crate::roles::catalog_in(Some(&repo), &global, &[]);

        let bundle = export(&catalog, "squad").unwrap();
        let f = |kind, name: &str, from, text: &str| BundleFile { kind, name: name.into(), from, text: text.into() };
        assert_eq!(
            bundle.files,
            [
                f(Kind::Team, "squad", RoleSource::Repo, TEAM),
                f(Kind::Role, "dev", RoleSource::Global, DEV),
                f(Kind::Way, "dev-way", RoleSource::Global, "Tests first.  \n"),
                f(Kind::Way, "team-way", RoleSource::Repo, "Small steps.\n"),
            ]
        );
        // The built-in worker follows no way of its own.
        assert_eq!(bundle.builtins, [Builtin { kind: Kind::Role, name: "omakase-worker".into() }]);
        assert_eq!(bundle.team, "squad");
        assert_eq!(parse(&bundle.to_text()), Ok(bundle.clone()));
        assert!(bundle.to_text().contains("\"miradorTeamBundle\": 1"));
        assert!(bundle.to_text().contains("\"from\": \"global\""));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refuses_what_it_cannot_carry() {
        let (root, repo, global) = dirs("refuse");
        std::fs::write(repo.join("teams/config-team.md"), "---\nmembers:\n  - role: fromjson\n---\n").unwrap();
        std::fs::write(repo.join("teams/broken.md"), "---\nmembers:\n  - role: nobody\n---\n").unwrap();
        let json = AgentRole { name: "fromjson".into(), harness: Harness::Claude, ..Default::default() };
        let catalog = crate::roles::catalog_in(Some(&repo), &global, &[json]);

        assert!(export(&catalog, "config-team").unwrap_err().contains("move it to a roles/ file"));
        assert!(export(&catalog, "omakase").unwrap_err().contains("ships with Mirador"));
        assert!(export(&catalog, "broken").unwrap_err().contains("no role `nobody`"));
        assert!(export(&catalog, "ghost").unwrap_err().contains("no team `ghost`"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_only_a_bundle_it_can_read() {
        let v2 = r#"{ "miradorTeamBundle": 2, "team": "t", "files": [], "builtins": [] }"#;
        assert!(parse(v2).unwrap_err().contains("version 2"));
        assert!(parse(r#"{ "team": "t" }"#).unwrap_err().contains("no `miradorTeamBundle`"));
        assert!(parse("not json").is_err());
        let config = r#"{ "miradorTeamBundle": 1, "team": "t", "builtins": [],
            "files": [ { "kind": "role", "name": "r", "from": "config", "text": "R." } ] }"#;
        assert!(parse(config).is_err());
        let big = format!(r#"{{ "miradorTeamBundle": 1, "team": "{}" }}"#, "x".repeat(MAX_TEXT));
        assert!(parse(&big).unwrap_err().contains("larger than"));
    }

    /// The squad of the export test, exported from dirs of its own.
    fn squad(name: &str) -> Bundle {
        let (root, repo, global) = dirs(&format!("{name}-from"));
        std::fs::write(repo.join("teams/squad.md"), TEAM).unwrap();
        std::fs::write(global.join("roles/dev.md"), DEV).unwrap();
        std::fs::write(repo.join("ways/team-way.md"), "Small steps.\n").unwrap();
        std::fs::write(global.join("ways/dev-way.md"), "Tests first.\n").unwrap();
        let bundle = export(&crate::roles::catalog_in(Some(&repo), &global, &[]), "squad").unwrap();
        let _ = std::fs::remove_dir_all(&root);
        bundle
    }

    /// Fresh dirs to import into: a repository and a config directory.
    fn into(name: &str) -> (PathBuf, Places) {
        let root = std::env::temp_dir().join(format!("mira-team-bundle-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("repo/.mirador")).unwrap();
        std::fs::create_dir_all(root.join("config")).unwrap();
        (root.clone(), Places { repo: Some(root.join("repo/.mirador")), global: root.join("config") })
    }

    /// Every file under `dir`, as `<kind dir>/<file>` with `/` whatever
    /// the OS writes between them.
    fn written(dir: &std::path::Path) -> Vec<String> {
        let mut out: Vec<String> = ["roles", "ways", "teams"]
            .iter()
            .flat_map(|d| std::fs::read_dir(dir.join(d)).into_iter().flatten().flatten())
            .map(|e| {
                let path = e.path();
                let parts: Vec<String> =
                    path.strip_prefix(dir).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
                parts.join("/")
            })
            .collect();
        out.sort();
        out
    }

    fn states(plan: &TeamImportPlan) -> Vec<(String, PlannedState)> {
        plan.files.iter().map(|f| (f.name.clone(), f.state)).collect()
    }

    #[test]
    fn an_exported_team_installs_and_starts() {
        let bundle = squad("roundtrip");
        let (root, places) = into("roundtrip");
        let plan = install(&bundle, &[], &places, RoleSource::Global, None).unwrap();
        assert_eq!(plan.team, "squad");
        assert_eq!(plan.builtins, [CatalogRef { kind: CatalogKind::Role, name: "omakase-worker".into() }]);
        assert!(plan.files.iter().all(|f| f.state == PlannedState::New));
        assert_eq!(written(&places.global), ["roles/dev.md", "teams/squad.md", "ways/dev-way.md", "ways/team-way.md"]);
        assert_eq!(std::fs::read_to_string(places.global.join("teams/squad.md")).unwrap(), TEAM);
        let catalog = crate::roles::catalog_in(None, &places.global, &[]);
        let team = catalog.teams.iter().find(|t| t.name == "squad").unwrap();
        assert_eq!(team.problem, None);
        assert!(crate::teams::team_weight(&catalog, team, "mira", 100.0).is_ok());

        // Again: everything is already there, and nothing is written.
        let before = std::fs::metadata(places.global.join("roles/dev.md")).unwrap().modified().unwrap();
        let again = install(&bundle, &[], &places, RoleSource::Global, None).unwrap();
        assert!(again.files.iter().all(|f| f.state == PlannedState::Same), "{:?}", states(&again));
        assert_eq!(std::fs::metadata(places.global.join("roles/dev.md")).unwrap().modified().unwrap(), before);

        // A file changed since: refused, and the one missing is not written.
        std::fs::write(places.global.join("roles/dev.md"), "Mine now.\n").unwrap();
        std::fs::remove_file(places.global.join("ways/team-way.md")).unwrap();
        let p = super::plan(&bundle, &[], &places, RoleSource::Global, None).unwrap();
        assert_eq!(p.files[1].state, PlannedState::Conflict);
        assert_eq!(p.files[3].state, PlannedState::New);
        let e = install(&bundle, &[], &places, RoleSource::Global, None).unwrap_err();
        // The message names the file as the OS writes its path.
        let dev = std::path::Path::new("roles").join("dev.md");
        assert!(e.contains(&dev.display().to_string()) && e.contains("--rename"), "{e}");
        assert!(!places.global.join("ways/team-way.md").exists());
        assert_eq!(std::fs::read_to_string(places.global.join("roles/dev.md")).unwrap(), "Mine now.\n");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_renamed_import_installs_beside_and_follows_its_own_names() {
        let bundle = squad("rename");
        let (root, places) = into("rename");
        install(&bundle, &[], &places, RoleSource::Global, None).unwrap();
        let plan = install(&bundle, &[], &places, RoleSource::Global, Some("acme")).unwrap();
        assert_eq!(plan.team, "acme-squad");
        assert_eq!(
            states(&plan).into_iter().map(|(n, _)| n).collect::<Vec<_>>(),
            ["acme-squad", "acme-dev", "acme-dev-way", "acme-team-way"]
        );
        assert_eq!(plan.grants[0].role, "acme-dev");
        let team = std::fs::read_to_string(places.global.join("teams/acme-squad.md")).unwrap();
        assert!(team.contains("role: acme-dev") && team.contains("way: acme-team-way"), "{team}");
        // A built-in keeps its name.
        assert!(team.contains("role: omakase-worker"), "{team}");
        assert!(team.contains("The charter."));
        let dev = std::fs::read_to_string(places.global.join("roles/acme-dev.md")).unwrap();
        assert!(dev.contains("way: acme-dev-way"), "{dev}");
        let catalog = crate::roles::catalog_in(None, &places.global, &[]);
        let renamed = catalog.teams.iter().find(|t| t.name == "acme-squad").unwrap();
        assert_eq!(renamed.problem, None);
        assert!(renamed.members.iter().all(|m| m.role != "dev"));
        // Its members are called what the charter calls them, as before.
        let original = catalog.teams.iter().find(|t| t.name == "squad").unwrap();
        let names = |t| crate::teams::seats(t).into_iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(names(original), ["dev", "omakase-worker", "tester"]);
        assert_eq!(names(renamed), names(original));
        assert!(super::plan(&bundle, &[], &places, RoleSource::Global, Some("../x")).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn warns_of_what_the_repository_would_shadow() {
        let bundle = squad("shadow");
        let (root, places) = into("shadow");
        std::fs::create_dir_all(places.repo.as_ref().unwrap().join("roles")).unwrap();
        std::fs::write(places.repo.as_ref().unwrap().join("roles/dev.md"), "Theirs.\n").unwrap();
        let plan = plan(&bundle, &[], &places, RoleSource::Global, None).unwrap();
        assert_eq!(plan.warnings.len(), 1);
        assert!(plan.warnings[0].contains("role `dev`"), "{:?}", plan.warnings);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn bundle_of(files: &[(Kind, &str, &str)], builtins: &[(Kind, &str)]) -> Bundle {
        Bundle {
            mirador_team_bundle: VERSION,
            team: "t".into(),
            files: files
                .iter()
                .map(|(kind, name, text)| BundleFile { kind: *kind, name: (*name).into(), from: RoleSource::Global, text: (*text).into() })
                .collect(),
            builtins: builtins.iter().map(|(kind, name)| Builtin { kind: *kind, name: (*name).into() }).collect(),
        }
    }

    const T: &str = "---\nmembers:\n  - role: r\n---\n";

    #[test]
    fn grants_say_what_each_role_may_do_and_a_repository_gives_none() {
        let (root, places) = into("grants");
        let r = "---\nmcp: [github]\nskills: []\ntools:\n  allow: [\"Bash(npm test)\"]\n  deny: [\"Bash(git push *)\"]\n---\nR.\n";
        let b = bundle_of(&[(Kind::Team, "t", T), (Kind::Role, "r", r)], &[]);
        let plan = plan(&b, &[], &places, RoleSource::Global, None).unwrap();
        let g = &plan.grants[0];
        assert_eq!((g.role.as_str(), g.harness), ("r", cmux_protocol::Harness::Claude));
        assert_eq!(g.tools_allow, ["Bash(npm test)"]);
        assert_eq!(g.tools_deny, ["Bash(git push *)"]);
        assert_eq!(g.mcp, Some(vec!["github".to_string()]));
        assert_eq!(g.skills, Some(vec![]));
        assert_eq!(g.plugins, None);

        let e = install(&b, &[], &places, RoleSource::Repo, None).unwrap_err();
        assert!(e.contains("cannot allow tools") && e.contains(" r "), "{e}");
        let codex = bundle_of(&[(Kind::Team, "t", T), (Kind::Role, "r", "---\nharness: codex\nprofile: yolo\n---\nR.\n")], &[]);
        assert!(install(&codex, &[], &places, RoleSource::Repo, None).is_err());
        // Taking tools away is a repository's to do.
        let deny = bundle_of(&[(Kind::Team, "t", T), (Kind::Role, "r", "---\ntools:\n  deny: [Bash]\n---\nR.\n")], &[]);
        install(&deny, &[], &places, RoleSource::Repo, None).unwrap();
        assert_eq!(written(places.repo.as_ref().unwrap()), ["roles/r.md", "teams/t.md"]);
        assert!(written(&places.global).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refuses_a_bad_bundle_before_writing_anything() {
        let (root, places) = into("bad");
        let r = (Kind::Role, "r", "R.\n");
        let bad = [
            ("cannot name", bundle_of(&[(Kind::Team, "t", T), r, (Kind::Role, "../x", "R.")], &[])),
            ("two roles called `r`", bundle_of(&[(Kind::Team, "t", T), r, r], &[])),
            ("its team file is `t`", Bundle { team: "other".into(), ..bundle_of(&[(Kind::Team, "t", T), r], &[]) }),
            ("one team file, this one 0", bundle_of(&[r], &[])),
            ("role `q` is not in the bundle", bundle_of(&[(Kind::Team, "t", "---\nmembers:\n  - role: r\n  - role: q\n---\n"), r], &[])),
            ("`w`, which r follows", bundle_of(&[(Kind::Team, "t", T), (Kind::Role, "r", "---\nway: w\n---\nR.")], &[])),
            ("role `r`: frontmatter", bundle_of(&[(Kind::Team, "t", T), (Kind::Role, "r", "---\nmodel: [x\n---\n")], &[])),
            ("no built-in role `nobody`", bundle_of(&[(Kind::Team, "t", T), r], &[(Kind::Role, "nobody")])),
        ];
        for (why, b) in bad {
            let e = install(&b, &[], &places, RoleSource::Global, None).unwrap_err();
            assert!(e.contains(why), "{why}: {e}");
        }
        assert!(written(&places.global).is_empty());
        // The same team, whole, goes in.
        install(&bundle_of(&[(Kind::Team, "t", T), r], &[]), &[], &places, RoleSource::Global, None).unwrap();
        assert_eq!(written(&places.global), ["roles/r.md", "teams/t.md"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
