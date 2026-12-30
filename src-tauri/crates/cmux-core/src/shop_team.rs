//! One team of a shop, as the Shop pane and `mira team show` present it
//! before anything is installed: what its members may do, who they are,
//! what they are told (each role's file, the charter, the ways of
//! working, the skills it ships), what they cost, how they work, its README and the install's
//! plan. All
//! of it from the team's own folder at the commit fetched
//! ([`crate::shop::team_in`]), never from the index's description of it.

use cmux_protocol::{
    AgentRole, Flow, FlowBand, FlowColumn, FlowLayout, FlowRow, NoteBlock, NoteSpan, RoleSource, Shop, ShopMemberDetail,
    ShopShippedSkill, ShopSkillDetail, ShopSkillFile, ShopTeamDetail, ShopWayDetail,
};

use crate::role_files::{Kind, Places};
use crate::shop::Fetched;

/// The detail of team `team` of the shop `from` (a listed shop's name,
/// or a URL), fetched now; its plan is an install into `places`, as
/// `team install` without `--yes`. `mira` is how a member's prompt calls
/// it, and `warn_usd` the cost warning, as for `team cost`.
pub fn detail(shops: &[Shop], from: &str, team: &str, places: &Places, mira: &str, warn_usd: f64) -> Result<ShopTeamDetail, String> {
    let (shop, url) = crate::shop::source(shops, from)?;
    crate::shop::fetched(&url, |fetched| detail_in(fetched, shop.clone(), &url, team, places, (mira, warn_usd)))
}

pub(crate) fn detail_in(
    fetched: &Fetched,
    shop: Option<String>,
    url: &str,
    team: &str,
    places: &Places,
    (mira, warn_usd): (&str, f64),
) -> Result<ShopTeamDetail, String> {
    let files = crate::shop::team_in(&fetched.dir, team)?;
    let mut entry = files.entry.clone();
    let builtins: Vec<AgentRole> = crate::builtin::of("roles")
        .filter_map(|(_, name, text)| crate::roles::parse_role(&name, text).ok().map(|(role, _)| role))
        .collect();
    crate::shop::with_builtin_roles(std::slice::from_mut(&mut entry), &builtins);
    let folder = fetched.dir.join(&entry.path);
    let read = |file: &str| std::fs::read_to_string(folder.join(file)).map_err(|e| format!("{}/{file}: {e}", entry.path));
    let members: Vec<String> = entry.members.iter().map(|m| m.name.clone()).collect();
    let flow = crate::shop::parse_flow(&read("flow.json")?, &members).map_err(|e| format!("{}/{e}", entry.path))?;
    let readme = without_images(crate::notes::parse(&read("README.md")?));
    let plan = crate::team_bundle::plan(&files.bundle, &files.skills, places, RoleSource::Global, None)?;

    // The team as an install would leave it, read as the catalog reads
    // any: its roles, its ways and the built-ins, nothing of the person's.
    let scratch = std::env::temp_dir().join(format!("mira-shop-team-{}", uuid::Uuid::new_v4().simple()));
    let alone = Places { repo: None, global: scratch.clone() };
    let installed = crate::team_bundle::install(&files.bundle, &[], &alone, RoleSource::Global, None)
        .map(|_| crate::roles::catalog_in(None, &scratch, &[]));
    let _ = std::fs::remove_dir_all(&scratch);
    let catalog = installed?;
    let def = catalog.teams.iter().find(|t| t.name == team).ok_or_else(|| format!("the bundle has no team `{team}`"))?;
    let (cost, cost_problem) = match crate::teams::team_weight(&catalog, def, mira, warn_usd) {
        Ok(weight) => (Some(weight), None),
        Err(e) => (None, Some(e)),
    };

    let lifelines: Vec<(&str, &str, bool)> =
        entry.members.iter().map(|m| (m.name.as_str(), m.role.as_str(), m.lead)).collect();
    let flow_layout = flow_layout(&flow, &lifelines);
    let required = &files.meta.required_skills;
    let seats = crate::teams::seats(def);
    // What a start tells each member besides its role's file: its role's
    // way and the team's (`roles::role_layers`, `teams::seat_layers`),
    // each way once, read from the same catalog.
    let mut ways: Vec<ShopWayDetail> = Vec::new();
    for seat in &seats {
        let role_way = catalog.roles.iter().find(|r| r.name == seat.role).and_then(|r| r.way.as_ref());
        let role_way = role_way.and_then(|name| catalog.ways.iter().find(|w| &w.name == name));
        for way in role_way.into_iter().chain(crate::teams::team_way(&catalog, def, &seat.role)) {
            match ways.iter_mut().find(|w| w.name == way.name) {
                Some(w) if w.members.contains(&seat.name) => {}
                Some(w) => w.members.push(seat.name.clone()),
                None => ways.push(ShopWayDetail {
                    name: way.name.clone(),
                    builtin: way.source == RoleSource::Builtin,
                    members: vec![seat.name.clone()],
                    prompt: way.prompt.clone(),
                }),
            }
        }
    }
    // Each skill the team ships, read from the files an install would
    // write, each already capped by `shop::skill_files`.
    let mut shipped_skills: Vec<ShopShippedSkill> = Vec::new();
    for f in &files.skills {
        if shipped_skills.last().is_none_or(|s| s.name != f.skill) {
            let members = seats
                .iter()
                .filter(|seat| {
                    let role = catalog.roles.iter().find(|r| r.name == seat.role);
                    role.and_then(|r| r.skills.as_ref()).is_some_and(|names| names.contains(&f.skill))
                })
                .map(|seat| seat.name.clone())
                .collect();
            shipped_skills.push(ShopShippedSkill { name: f.skill.clone(), members, files: Vec::new() });
        }
        let skill = shipped_skills.last_mut().expect("pushed above");
        skill.files.push(ShopSkillFile {
            name: f.file.clone(),
            bytes: f.bytes.len() as u64,
            text: String::from_utf8(f.bytes.clone()).ok(),
        });
    }
    for skill in &mut shipped_skills {
        skill.files.sort_by_key(|f| f.name != "SKILL.md");
    }
    let members = seats
        .iter()
        .map(|seat| {
            let role = catalog.roles.iter().find(|r| r.name == seat.role).cloned().unwrap_or_default();
            let skills: Option<Vec<ShopSkillDetail>> = role.skills.as_ref().map(|names| {
                names
                    .iter()
                    .map(|name| ShopSkillDetail {
                        name: name.clone(),
                        files: files.skills.iter().filter(|f| &f.skill == name).map(|f| f.file.clone()).collect(),
                        required: required.contains(name) || name.contains(':'),
                    })
                    .collect()
            });
            let prompt = files
                .bundle
                .files
                .iter()
                .find(|f| f.kind == Kind::Role && f.name == seat.role)
                .map(|f| f.text.clone())
                .or_else(|| crate::builtin::of("roles").find(|(_, name, _)| *name == seat.role).map(|(_, _, text)| text.to_string()))
                .unwrap_or_default();
            let (allow, deny) = role.tools.clone().map(|t| (t.allow, t.deny)).unwrap_or_default();
            ShopMemberDetail {
                name: seat.name.clone(),
                role: seat.role.clone(),
                builtin: role.source == RoleSource::Builtin,
                harness: role.harness,
                model: role.model.clone(),
                effort: role.effort.clone(),
                risks: risks(&role, skills.as_deref()),
                allow,
                deny,
                mcp: role.mcp.clone(),
                plugins: role.plugins.clone(),
                skills,
                prompt,
            }
        })
        .collect();
    Ok(ShopTeamDetail {
        official: shop.as_deref().is_some_and(crate::shop::is_official),
        shop,
        url: url.into(),
        commit: fetched.commit.clone(),
        team: entry,
        required_skills: required.clone(),
        members,
        charter: def.prompt.clone(),
        ways,
        shipped_skills,
        cost,
        cost_problem,
        flow,
        flow_layout,
        readme,
        plan,
    })
}

/// `flow` as a sequence diagram: a column for each actor, in the flow's
/// order, then for each of `members` (name, role, lead) in the team's; a
/// row for each edge, phase by phase, each phase's in its order; and each
/// phase's span of rows. An edge naming neither an actor nor a member,
/// which `parse_flow` refuses, is drawn from or to the first column.
pub fn flow_layout(flow: &Flow, members: &[(&str, &str, bool)]) -> FlowLayout {
    let subagents = |member: &str| -> Vec<String> {
        flow.subagents.iter().filter(|s| s.member == member).map(|s| s.description.clone()).collect()
    };
    let mut ids: Vec<&str> = Vec::new();
    let mut columns = Vec::new();
    for actor in &flow.actors {
        columns.push(FlowColumn {
            index: columns.len() as u32,
            label: actor.label.clone(),
            sublabel: None,
            lead: false,
            subagents: Vec::new(),
        });
        ids.push(&actor.id);
    }
    for (name, role, lead) in members {
        columns.push(FlowColumn {
            index: columns.len() as u32,
            label: (*name).into(),
            sublabel: Some((*role).into()),
            lead: *lead,
            subagents: subagents(name),
        });
        ids.push(name);
    }
    let column = |id: &str| ids.iter().position(|c| *c == id).unwrap_or(0) as u32;
    let mut rows = Vec::new();
    let mut phases = Vec::new();
    for phase in &flow.phases {
        let first = rows.len() as u32;
        for edge in phase.edges.iter().filter_map(|id| flow.edges.iter().find(|e| &e.id == id)) {
            rows.push(FlowRow { index: rows.len() as u32, from: column(&edge.from), to: column(&edge.to), label: edge.label.clone() });
        }
        if rows.len() as u32 > first {
            phases.push(FlowBand { name: phase.name.clone(), first, last: rows.len() as u32 - 1, repeat: phase.repeat.clone() });
        }
    }
    FlowLayout { columns, rows, phases }
}

/// What `role` may do that a person should read before installing it,
/// only as its file says: each rule it allows without asking, the most
/// far-reaching first (any command, which takes in the rest, then a push
/// or a merge, a command, an edit), a Codex
/// profile, which can turn Codex's sandbox and approvals off, and the
/// MCP servers, plugins and skills it keeps (`skills`, its list's) —
/// all of the person's when it lists none, which silence beside another
/// member's "only" would hide.
pub(crate) fn risks(role: &AgentRole, skills: Option<&[ShopSkillDetail]>) -> Vec<String> {
    let mut allowed: Vec<(u8, String)> = role
        .tools
        .iter()
        .flat_map(|t| &t.allow)
        .map(|rule| {
            // The Bash tool itself, not another whose name starts so
            // (BashOutput).
            let bash = match rule.as_str() {
                "Bash" => Some(""),
                _ => rule.strip_prefix("Bash(").and_then(|r| r.strip_suffix(')')).map(str::trim),
            };
            let (rank, what) = match bash {
                Some("" | "*") => (0, "may run any command without asking"),
                Some(command) if pushes_and_merges(command) => (1, "may push and merge without asking"),
                Some(command) if command.contains("git push") => (1, "may push without asking"),
                Some(command) if command.contains("merge") => (2, "may merge without asking"),
                Some(_) => (3, "may run without asking"),
                None if ["Edit", "Write", "MultiEdit", "NotebookEdit"].iter().any(|t| rule.starts_with(t)) => {
                    (4, "may edit files without asking")
                }
                None => (5, "allowed without asking"),
            };
            (rank, format!("{what}: {rule}"))
        })
        .collect();
    allowed.sort_by_key(|(rank, _)| *rank);
    let mut out: Vec<String> = allowed.into_iter().map(|(_, line)| line).collect();
    if let Some(profile) = &role.profile {
        out.push(format!("runs on Codex profile `{profile}`, which can turn Codex's sandbox and approvals off"));
    }
    let only = |what: &str, names: &Option<Vec<String>>| match names {
        None => format!("{what}: all of yours"),
        Some(n) if n.is_empty() => format!("no {what}"),
        Some(n) => format!("{what} only: {}", n.join(", ")),
    };
    out.push(only("MCP servers", &role.mcp));
    out.push(only("plugins", &role.plugins));
    match skills {
        None => out.push("skills: all of yours".into()),
        Some([]) => out.push("no skills".into()),
        Some(_) => {}
    }
    for skill in skills.unwrap_or_default() {
        out.push(match (skill.required, skill.files.is_empty()) {
            (true, _) | (false, true) => format!("skill `{}`: you must have it already", skill.name),
            (false, false) => format!("skill `{}`: ships {}", skill.name, skill.files.join(", ")),
        });
    }
    out
}

/// A Bash rule's command, a prefix a wildcard ends, that reaches
/// `git push`, `git merge` or `gh pr merge` from short of the whole
/// subcommand: `git *`, `git:*`, `gh pr *`, and a word cut short, as
/// `git p*` or `g*`. `git push *` itself is a push and no more, and a
/// prefix that names another subcommand (`git log *`) reaches none.
fn pushes_and_merges(command: &str) -> bool {
    let Some(prefix) = command.strip_suffix('*') else { return false };
    let prefix = prefix.strip_suffix(':').unwrap_or(prefix).trim();
    ["git push", "git merge", "gh pr merge"].iter().any(|full| full.starts_with(prefix) && *full != prefix)
}

/// `blocks` with each image standing as its alt text. A shop's images
/// are not shown yet: they would have to come from the shop itself and
/// be checked from their bytes, as release notes' are.
fn without_images(blocks: Vec<NoteBlock>) -> Vec<NoteBlock> {
    blocks
        .into_iter()
        .filter_map(|block| match block {
            NoteBlock::Image { alt, .. } if alt.trim().is_empty() => None,
            NoteBlock::Image { alt, .. } => Some(NoteBlock::Paragraph { spans: vec![NoteSpan::Text { text: alt }] }),
            NoteBlock::Quote { blocks } => Some(NoteBlock::Quote { blocks: without_images(blocks) }),
            other => Some(other),
        })
        .collect()
}
