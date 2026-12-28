//! Teams in the app: starting one in a tab of its own, and keeping track
//! of it there — listing its members, adding one, restarting those whose
//! agent exited or whose pane was closed, clearing them. The team's definition and the
//! rules for it are in `cmux_core::teams`; this is where it meets panes.

use tauri::{AppHandle, Emitter, State};

use cmux_protocol::{RoleSource, SeatState, SplitDir, TeamInfo, TeamMemberInfo, TeamRemote, TeamRun, TeamSeat};

use crate::commands::{
    emit_workspace, kill_panes, mark_launched, mark_remote_launched, prepare_launch, reach_remote, send_remote_launch,
    start_remote_agent, start_remote_launched,
};
use crate::AppState;

/// The directory `pane_id` (the focused pane when absent) works in.
pub(crate) fn cwd_of(state: &AppState, pane_id: Option<&str>) -> Option<String> {
    let pane = pane_id
        .map(str::to_string)
        .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    state
        .meta
        .lock()
        .unwrap()
        .get(&pane)
        .and_then(|m| m.cwd.clone())
        .or_else(cmux_core::config::default_cwd)
}

/// The directory `run`'s members are started again in, and whose roles
/// they take: `pane_id`'s when a member's, else the lead's or another
/// member's. Any other pane of the tab says nothing of the team's: a diff
/// may be of another checkout, a shell may have moved on.
fn restart_cwd(state: &AppState, run: &TeamRun, pane_id: Option<&str>) -> Option<String> {
    let mut seats: Vec<&TeamSeat> = run.members.iter().collect();
    seats.sort_by_key(|s| (Some(s.pane.as_str()) != pane_id, !s.lead));
    let of_member = {
        let meta = state.meta.lock().unwrap();
        seats.iter().find_map(|s| meta.get(&s.pane)?.cwd.clone())
    };
    of_member.or_else(|| cwd_of(state, pane_id))
}

/// How `mira` is called in a member's prompt: by its absolute path, since
/// the agent's shell may not have it on its PATH.
pub(crate) fn mira_for_prompt() -> String {
    crate::commands::mira_binary()
        .map(|p| cmux_core::pty::shell::quote_arg(&p.to_string_lossy()))
        .unwrap_or_else(|| "mira".into())
}

/// Starts `team` — the one `pane_id`'s directory sees — in a tab of its
/// own, each member told its teammates; `task` goes to the lead. Every
/// member's launch is worked out before any pane opens, so a team that
/// cannot start opens nothing. Returns the tab's id. `place` is where the
/// person chose in the palette's Where step (`commands::start_place`
/// resolves it; a host is never taken from the page): on a remote, every
/// member runs there; in a folder here, it is the team that folder sees,
/// every member working there. `skills` answers [`team_skills_question`].
#[tauri::command(async)]
pub fn start_team(
    app: AppHandle,
    state: State<'_, AppState>,
    team: String,
    task: Option<String>,
    pane_id: Option<String>,
    place: Option<cmux_protocol::StartPlace>,
    skills: Option<cmux_protocol::SkillsAnswer>,
) -> Result<String, String> {
    let (remote, folder) = match crate::commands::start_place(&state, pane_id.as_deref(), place)? {
        cmux_core::teams::Place::Local(folder) => (None, folder),
        cmux_core::teams::Place::Remote(host, dir) => (Some((host, dir)), None),
    };
    start_team_from(app, state, team, task, pane_id, None, "you".into(), remote, folder, skills)
}

/// What starting `team` at `place` from `pane_id` asks about the skills
/// it brings (`team_skills::question`), for the palette to ask before it
/// starts: none when nothing needs asking. Only here: a remote start
/// sets up no skills, its roles may not limit them there.
#[tauri::command(async)]
pub fn team_skills_question(
    state: State<'_, AppState>,
    team: String,
    pane_id: Option<String>,
    place: Option<cmux_protocol::StartPlace>,
) -> Result<Option<cmux_protocol::TeamSkillsQuestion>, String> {
    let folder = match crate::commands::start_place(&state, pane_id.as_deref(), place)? {
        cmux_core::teams::Place::Local(folder) => folder,
        cmux_core::teams::Place::Remote(..) => return Ok(None),
    };
    let Some(cwd) = start_cwd(&state, pane_id.as_deref(), folder)? else { return Ok(None) };
    let catalog = cmux_core::roles::catalog(Some(std::path::Path::new(&cwd)));
    Ok(cmux_core::team_skills::question(&catalog, &team, std::path::Path::new(&cwd), || skills_seen(&cwd)))
}

/// The skills a member's Claude Code would load in `cwd`, asked as its
/// launch asks before checking a role against them
/// (`commands::prepare_launch`): so a skill in some account's folder that
/// the members' account does not load is not taken for theirs. None
/// when Claude Code cannot say: a skip is then not remembered, rather
/// than the start refused.
fn skills_seen(cwd: &str) -> Vec<String> {
    #[cfg(unix)]
    let path = cmux_core::pty::shell::interactive_path();
    #[cfg(not(unix))]
    let path: Option<&str> = None;
    cmux_core::role_limits::probe(Some(std::path::Path::new(cwd)), path).map(|i| i.skills).unwrap_or_default()
}

/// Where a team starts on this computer: `folder`, checked, else
/// `pane_id`'s directory.
fn start_cwd(state: &AppState, pane_id: Option<&str>, folder: Option<String>) -> Result<Option<String>, String> {
    match folder {
        Some(folder) => cmux_core::teams::start_folder(&folder).map(Some),
        None => Ok(cwd_of(state, pane_id)),
    }
}

/// [`start_team`], its task logged as given by `from`: a person, from the
/// app; whoever ran `mira team start`, from the socket. `title` is the
/// task's card's, instead of one made from the task. `remote` runs every
/// member on that ssh host, in that directory there: the team and its
/// roles are still this computer's, each member's files sent there as an
/// agent's on a remote are (`commands::send_remote_launch`), all before
/// the tab opens; each starts there once its pane is in it. Each is told
/// its teammates call `mira` by its path there. `folder` starts it in
/// that folder on this computer instead of `pane_id`'s directory: the
/// team is the one it sees, and every member works there. `skills`
/// answers whether to set up the skills the team brings in the project
/// (`team_skills::decide`): without an answer when one is needed, the
/// start is refused with the question, before any pane opens.
#[allow(clippy::too_many_arguments)]
pub fn start_team_from(
    app: AppHandle,
    state: State<'_, AppState>,
    team: String,
    task: Option<String>,
    pane_id: Option<String>,
    title: Option<String>,
    from: String,
    remote: Option<(String, String)>,
    folder: Option<String>,
    skills: Option<cmux_protocol::SkillsAnswer>,
) -> Result<String, String> {
    if folder.is_some() && remote.is_some() {
        return Err("a team on a remote works in its directory there, not in --cwd".into());
    }
    let cwd = start_cwd(&state, pane_id.as_deref(), folder)?;
    let catalog = cmux_core::roles::catalog(cwd.as_deref().map(std::path::Path::new));
    let def = catalog
        .teams
        .iter()
        .find(|t| t.name == team)
        .ok_or_else(|| format!("no team `{team}` (`mira team list --defined` lists them)"))?;
    if let Some(problem) = &def.problem {
        return Err(format!("team `{team}`: {problem}"));
    }
    // Before the launches: a role's list of skills is checked against what
    // Claude Code sees, which must include the skills set up here.
    if let (None, Some(cwd)) = (&remote, &cwd) {
        cmux_core::team_skills::decide(&catalog, &team, std::path::Path::new(cwd), skills, || skills_seen(cwd))?;
    }
    let seats = cmux_core::teams::seats(def);
    if remote.is_some() {
        for seat in &seats {
            cmux_core::roles::refuse_on_remote(&catalog, &seat.role).map_err(|e| format!("team `{team}`, member `{}`: {e}", seat.name))?;
        }
    }
    let there = remote.as_ref().map(|(host, _)| reach_remote(host)).transpose()?;
    let mira = there.as_ref().map_or_else(mira_for_prompt, |r| r.mira.clone());
    let panes = cmux_core::state::Workspace::fresh_pane_ids(seats.len());
    let mut launches = Vec::new();
    for (seat, pane) in seats.iter().zip(&panes) {
        let roster = cmux_core::teams::seat_layers(&catalog, def, seat, &seats, &mira);
        let task = task.as_deref().filter(|_| seat.lead);
        let member = |e: String| format!("team `{team}`, member `{}`: {e}", seat.name);
        let launch = prepare_launch(Some(&seat.role), cmux_protocol::Harness::Claude, Some(&catalog), cwd.as_deref(), &roster, Some(&seat.name), task, None)
            .map_err(member)?;
        let sent = match (&there, &remote) {
            (Some(there), Some((_, dir))) => Some(send_remote_launch(there, pane, dir, &launch, task).map_err(member)?),
            _ => None,
        };
        launches.push((launch, sent));
    }

    let run = TeamRun {
        name: def.name.clone(),
        members: seats
            .iter()
            .zip(&panes)
            .map(|(s, p)| TeamSeat { name: s.name.clone(), role: s.role.clone(), pane: p.clone(), lead: s.lead })
            .collect(),
        remote: remote.map(|(host, dir)| TeamRemote { host, dir }),
    };
    let root = cmux_core::teams::layout(&panes, def.layout.as_deref());
    let tab = state.workspace.lock().unwrap().new_team_tab(root, run, &def.name);
    let mut runs = Vec::new();
    {
        let mut meta = state.meta.lock().unwrap();
        for (pane, (launch, sent)) in panes.iter().zip(launches) {
            let entry = meta.entry(pane.clone()).or_default();
            match (sent, &there) {
                (Some(sent), Some(there)) => {
                    runs.push(sent.run.clone());
                    mark_remote_launched(entry, there, sent);
                }
                _ => mark_launched(entry, launch, cwd.clone()),
            }
        }
    }
    if let Some(there) = &there {
        for ((seat, pane), run) in seats.iter().zip(&panes).zip(&runs) {
            if let Err(e) = start_remote_agent(there, pane, run) {
                // Nobody has seen the tab yet: it goes as if never opened,
                // and with it what the members started before this one
                // already reported; they are ended there, as any closed
                // remote agent is.
                let killed = state.workspace.lock().unwrap().close_tab(&tab);
                kill_panes(&app, &state, &killed);
                return Err(format!("team `{team}`, member `{}`: {e}", seat.name));
            }
        }
    }
    emit_workspace(&app);
    let lead = seats.iter().zip(&panes).find(|(s, _)| s.lead).map(|(_, p)| p);
    if let (Some(lead), Some(task)) = (lead, &task) {
        crate::tasks::given(&app, cmux_protocol::TaskSource::TeamStart, from, lead, task, None, title);
    }
    Ok(tab)
}

/// What team `team` — the one `pane_id`'s directory sees — tells its
/// members, in tokens, and the least that costs per turn
/// (`teams::team_weight`).
#[tauri::command]
pub fn team_cost(state: State<'_, AppState>, team: String, pane_id: Option<String>) -> Result<cmux_protocol::TeamWeight, String> {
    let cwd = cwd_of(&state, pane_id.as_deref());
    let catalog = cmux_core::roles::catalog(cwd.as_deref().map(std::path::Path::new));
    let def = catalog
        .teams
        .iter()
        .find(|t| t.name == team)
        .ok_or_else(|| format!("no team `{team}` (`mira team list --defined` lists them)"))?;
    let warn_usd = state.config.lock().unwrap().team_cost_warn_usd;
    cmux_core::teams::team_weight(&catalog, def, &mira_for_prompt(), warn_usd)
}

/// Where `pane_id`'s (else the focused pane's) role files are: its
/// repository's `.mirador` and the config directory.
fn places_of(state: &AppState, pane_id: Option<&str>) -> cmux_core::role_files::Places {
    let pane = pane_id.map(str::to_string).unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    let meta = state.meta.lock().unwrap();
    let m = meta.get(&pane);
    let cwd = m.and_then(|m| m.cwd.clone()).or_else(cmux_core::config::default_cwd);
    let repo_root = m.and_then(|m| m.repo_root.clone());
    cmux_core::role_files::Places::of(cwd.as_deref().map(std::path::Path::new), repo_root.as_deref().map(std::path::Path::new))
}

/// Team `team`, as `pane_id`'s directory sees it, as a bundle's text.
pub fn team_export(state: &AppState, team: &str, pane_id: Option<String>) -> Result<String, String> {
    let cwd = cwd_of(state, pane_id.as_deref());
    let catalog = cmux_core::roles::catalog(cwd.as_deref().map(std::path::Path::new));
    Ok(cmux_core::team_bundle::export(&catalog, team)?.to_text())
}

/// What importing the bundle `text` does — and with `yes`, does it, as
/// [`install_team`].
pub fn team_import(
    state: &AppState,
    text: &str,
    repo: bool,
    rename: Option<&str>,
    yes: bool,
    pane_id: Option<String>,
) -> Result<(cmux_protocol::TeamImportPlan, Option<String>), String> {
    import_bundle(state, &cmux_core::team_bundle::parse(text)?, &[], repo, rename, yes, pane_id)
}

/// [`team_import`] of a bundle already parsed, with the skills a shop's
/// team brings: a shop's team comes this way.
pub fn import_bundle(
    state: &AppState,
    bundle: &cmux_core::team_bundle::Bundle,
    skills: &[cmux_core::team_bundle::SkillFile],
    repo: bool,
    rename: Option<&str>,
    yes: bool,
    pane_id: Option<String>,
) -> Result<(cmux_protocol::TeamImportPlan, Option<String>), String> {
    let places = places_of(state, pane_id.as_deref());
    let target = if repo { RoleSource::Repo } else { RoleSource::Global };
    if !yes {
        return Ok((cmux_core::team_bundle::plan(bundle, skills, &places, target, rename)?, None));
    }
    install_team(state, bundle, skills, &places, cwd_of(state, pane_id.as_deref()).as_deref(), target, rename)
}

/// `team install`: the team `team` of the shop `from` (a listed shop's
/// name, or a URL), fetched and checked, then imported as [`team_import`]
/// imports. With `yes`, once installed, its pin is written beside it.
/// Answers the import, the shop's name if listed, its URL, the commit and
/// the team's version and license. With `read`, the commit the person
/// read the team at, a shop fetched at another one is refused.
#[allow(clippy::too_many_arguments)]
pub fn team_install(
    state: &AppState,
    from: &str,
    team: &str,
    repo: bool,
    rename: Option<&str>,
    yes: bool,
    pane_id: Option<String>,
    read: Option<&str>,
) -> Result<serde_json::Value, String> {
    let (shop, url) = cmux_core::shop::source(&cmux_core::config::shops_in(&crate::settings::saved_config()?), from)?;
    // The folder is read while the cache is held, so the pin's commit is
    // the one these files came from.
    let (commit, files) = cmux_core::shop::fetched(&url, |f| {
        f.at(read)?;
        Ok((f.commit.clone(), cmux_core::shop::team_in(&f.dir, team)?))
    })?;
    let (plan, problem) = import_bundle(state, &files.bundle, &files.skills, repo, rename, yes, pane_id)?;
    if yes {
        let pin = cmux_core::shop::Pin {
            url: url.clone(),
            commit: commit.clone(),
            path: files.entry.path.clone(),
            version: files.meta.version.clone(),
        };
        cmux_core::shop::write_pin(&plan, &pin)?;
    }
    Ok(serde_json::json!({
        "plan": plan,
        "problem": problem,
        "team": files.entry.name,
        "shop": shop,
        "url": url,
        "commit": commit,
        "version": files.meta.version,
        "license": files.entry.license,
    }))
}

/// The teams of the shop `shop`, or of every shop, each fetched now. One
/// shop asked for that cannot be read is the error; of every shop, each
/// that cannot is listed with its error, and the rest still are.
pub fn browse(shop: Option<String>) -> Result<Vec<cmux_protocol::BrowsedShop>, String> {
    let shops = cmux_core::config::shops_in(&crate::settings::saved_config()?);
    Ok(match shop {
        Some(name) => {
            let Some(shop) = shops.iter().find(|s| s.name == name.trim()) else {
                let names: Vec<&str> = shops.iter().map(|s| s.name.as_str()).collect();
                return Err(format!("there is no shop `{}`: the shops are {}", name.trim(), names.join(", ")));
            };
            vec![cmux_core::shop::browse(shop)?]
        }
        None => shops
            .iter()
            .map(|shop| {
                cmux_core::shop::browse(shop).unwrap_or_else(|error| cmux_protocol::BrowsedShop {
                    name: shop.name.clone(),
                    url: shop.url.clone(),
                    official: cmux_core::shop::is_official(&shop.name),
                    commit: None,
                    teams: Vec::new(),
                    error: Some(error),
                })
            })
            .collect(),
    })
}

/// Shows the shop pane if one is open, in whatever tab: the shops are
/// one list, so a second pane would only show them twice. Otherwise
/// opens one, a split of `pane_id` (the focused pane when absent) or a
/// tab of its own.
#[tauri::command]
pub fn open_shop(app: AppHandle, state: State<'_, AppState>, pane_id: Option<String>, tab: bool) -> Result<String, String> {
    if let Some(pane) = crate::commands::show_existing_pane(&app, &state, |m| m.shop) {
        return Ok(pane);
    }
    let source = pane_id
        .filter(|id| state.meta.lock().unwrap().contains_key(id))
        .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    let pane = if tab {
        state.workspace.lock().unwrap().new_tab().1
    } else {
        state.workspace.lock().unwrap().split_pane(&source, SplitDir::Row).ok_or_else(|| format!("no pane {source}"))?
    };
    state.meta.lock().unwrap().entry(pane.clone()).or_default().shop = true;
    emit_workspace(&app);
    Ok(pane)
}

/// The person asked a restored shop pane to fetch: from now on it does,
/// as one they opened.
#[tauri::command]
pub fn wake_shop(app: AppHandle, state: State<'_, AppState>, pane_id: String) {
    if let Some(m) = state.meta.lock().unwrap().get_mut(&pane_id) {
        m.shop_idle = false;
    }
    emit_workspace(&app);
}

/// Every shop's teams, for the shop pane: [`browse`] of them all, each
/// fetched now, off the main thread.
#[tauri::command(async)]
pub fn shop_browse() -> Result<Vec<cmux_protocol::BrowsedShop>, String> {
    browse(None)
}

/// Adds the shop at `url`, as `mira shop add` does: fetched and checked,
/// then saved under the name its shop.json gives, which is the answer.
#[tauri::command(async)]
pub fn shop_add(url: String) -> Result<String, String> {
    Ok(cmux_core::config::settings::add_shop(&url)?.0.name)
}

/// [`shop_team`], for the shop pane.
#[tauri::command(async)]
pub fn shop_team_detail(
    state: State<'_, AppState>,
    from: String,
    team: String,
    pane_id: Option<String>,
) -> Result<cmux_protocol::ShopTeamDetail, String> {
    shop_team(&state, &from, &team, pane_id)
}

/// Installs team `team` of the shop `from`, as `mira team install --yes`
/// does, for the shop pane once the person said yes there: answers what
/// [`team_install`] answers. `commit` is the one the pane showed: a
/// shop that has moved on since is refused, not installed unread.
#[tauri::command(async)]
pub fn shop_team_install(
    state: State<'_, AppState>,
    from: String,
    team: String,
    commit: String,
    pane_id: Option<String>,
) -> Result<serde_json::Value, String> {
    team_install(&state, &from, &team, false, None, true, pane_id, Some(&commit))
}

/// What the Shop pane shows of team `team` of the shop `from` (a listed
/// shop's name, or a URL), fetched now: its plan an install into
/// `pane_id`'s places, as [`team_install`] without `yes`.
pub fn shop_team(
    state: &AppState,
    from: &str,
    team: &str,
    pane_id: Option<String>,
) -> Result<cmux_protocol::ShopTeamDetail, String> {
    let shops = cmux_core::config::shops_in(&crate::settings::saved_config()?);
    let places = places_of(state, pane_id.as_deref());
    let warn_usd = state.config.lock().unwrap().team_cost_warn_usd;
    cmux_core::shop_team::detail(&shops, from, team, &places, &mira_for_prompt(), warn_usd)
}

/// Installs `bundle`, then checks the team as starting it from `cwd`
/// would, so a role it cannot start with (an effort its model does not
/// take) is said now, not at the first start: that is the second value.
pub fn install_team(
    state: &AppState,
    bundle: &cmux_core::team_bundle::Bundle,
    skills: &[cmux_core::team_bundle::SkillFile],
    places: &cmux_core::role_files::Places,
    cwd: Option<&str>,
    target: RoleSource,
    rename: Option<&str>,
) -> Result<(cmux_protocol::TeamImportPlan, Option<String>), String> {
    let plan = cmux_core::team_bundle::install(bundle, skills, places, target, rename)?;
    let catalog = cmux_core::roles::catalog(cwd.map(std::path::Path::new));
    let problem = match catalog.teams.iter().find(|t| t.name == plan.team) {
        None => Some(format!("this directory does not see team `{}`", plan.team)),
        Some(team) if team.source != target => Some(format!(
            "this repository's own team `{}` comes first here: import it again with --rename <prefix>",
            plan.team
        )),
        Some(team) => {
            let warn_usd = state.config.lock().unwrap().team_cost_warn_usd;
            cmux_core::teams::team_weight(&catalog, team, &mira_for_prompt(), warn_usd).err()
        }
    };
    Ok((plan, problem))
}

/// Every running team, for the frontend.
#[tauri::command]
pub fn list_teams(state: State<'_, AppState>) -> Vec<TeamInfo> {
    team_list(&state)
}

/// Every running team, with where each member is.
pub fn team_list(state: &AppState) -> Vec<TeamInfo> {
    let ws = state.workspace.lock().unwrap();
    let meta = state.meta.lock().unwrap();
    ws.tabs
        .iter()
        .filter_map(|tab| {
            let run = tab.team.as_ref()?;
            let in_tab = cmux_core::layout::pane_ids(&tab.root);
            Some(TeamInfo {
                tab_id: tab.id.clone(),
                name: run.name.clone(),
                members: run
                    .members
                    .iter()
                    .map(|seat| {
                        let m = meta.get(&seat.pane);
                        // On a remote, its agent is never seen here, only
                        // the pane's ssh: it runs while that does.
                        let running = match run.remote {
                            Some(_) => state.pty.is_running(&seat.pane),
                            None => m.is_some_and(|m| m.is_agent()),
                        };
                        let state = cmux_core::teams::seat_state(in_tab.contains(&seat.pane), running);
                        TeamMemberInfo {
                            name: seat.name.clone(),
                            role: seat.role.clone(),
                            pane: seat.pane.clone(),
                            lead: seat.lead,
                            status: m.filter(|_| state == SeatState::Running).and_then(|m| m.status()),
                            state,
                        }
                    })
                    .collect(),
                remote_host: run.remote.as_ref().map(|r| r.host.clone()),
            })
        })
        .collect()
}

/// The team of `pane_id`'s tab (the focused pane's when absent): its tab
/// id and what is running there.
pub(crate) fn team_here(state: &AppState, pane_id: Option<&str>) -> Result<(String, TeamRun), String> {
    let ws = state.workspace.lock().unwrap();
    let pane = pane_id.map(str::to_string).unwrap_or_else(|| ws.focused_pane());
    let tab = ws.tab_of_pane(&pane).ok_or_else(|| format!("no pane {pane}"))?;
    let run = tab
        .team
        .clone()
        .ok_or("this tab is not a team's: run it from a pane of the team's tab")?;
    Ok((tab.id.clone(), run))
}

/// What a member is told of its team now: the team as it stands, `with`
/// the member being started.
pub(crate) fn roster_now(
    run: &TeamRun,
    catalog: &cmux_protocol::RoleCatalog,
    seat: &cmux_core::teams::Seat,
    extra: Option<&cmux_core::teams::Seat>,
    mira: &str,
) -> Vec<cmux_protocol::PromptLayer> {
    let mut seats: Vec<cmux_core::teams::Seat> = run
        .members
        .iter()
        .map(|s| cmux_core::teams::Seat { name: s.name.clone(), role: s.role.clone(), lead: s.lead })
        .collect();
    if let Some(extra) = extra {
        seats.push(extra.clone());
    }
    // The team as defined, for its charter and way — or, if its file has
    // gone since it started, just its name.
    let def = catalog.teams.iter().find(|t| t.name == run.name).cloned().unwrap_or_else(|| {
        cmux_protocol::AgentTeam { name: run.name.clone(), ..Default::default() }
    });
    cmux_core::teams::seat_layers(catalog, &def, seat, &seats, mira)
}

/// Adds a `role` member to the team of `pane_id`'s tab, split from that
/// pane, with `task` as its first message. Its teammates learn of it from
/// `team list`. Returns its pane.
#[tauri::command(async)]
pub fn team_add(
    app: AppHandle,
    state: State<'_, AppState>,
    role: String,
    name: Option<String>,
    task: Option<String>,
    pane_id: Option<String>,
    title: Option<String>,
) -> Result<String, String> {
    team_add_from(app, state, role, name, task, pane_id, title, "you".into())
}

/// [`team_add`], its task logged as given by `from`: a person, from the
/// app; whoever ran `mira team add`, from the socket. `title` is the
/// task's card's, instead of one made from the task. A team running on a
/// remote gets its new member there, in its directory, as its other
/// members were started.
#[allow(clippy::too_many_arguments)]
pub fn team_add_from(
    app: AppHandle,
    state: State<'_, AppState>,
    role: String,
    name: Option<String>,
    task: Option<String>,
    pane_id: Option<String>,
    title: Option<String>,
    from: String,
) -> Result<String, String> {
    let (tab, run) = team_here(&state, pane_id.as_deref())?;
    if let Some(n) = name.as_deref().filter(|n| !cmux_core::roles::is_name(n)) {
        return Err(format!("`{n}` cannot name a member"));
    }
    let taken: Vec<&str> = run.members.iter().map(|s| s.name.as_str()).collect();
    let seat = cmux_core::teams::Seat {
        name: cmux_core::teams::new_seat_name(name.as_deref().unwrap_or(&role), &taken),
        role: role.clone(),
        lead: false,
    };
    let source = pane_id.unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    let cwd = cwd_of(&state, Some(&source));
    let catalog = cmux_core::roles::catalog(cwd.as_deref().map(std::path::Path::new));
    // On a remote team's computer, as its members were started
    // (`start_team_from`).
    let there = match &run.remote {
        Some(remote) => {
            cmux_core::roles::refuse_on_remote(&catalog, &role).map_err(|e| format!("team `{}`: {e}", run.name))?;
            Some((reach_remote(&remote.host)?, remote.dir.clone()))
        }
        None => None,
    };
    let mira = there.as_ref().map_or_else(mira_for_prompt, |(r, _)| r.mira.clone());
    let roster = roster_now(&run, &catalog, &seat, Some(&seat), &mira);
    let launch = prepare_launch(Some(&role), cmux_protocol::Harness::Claude, Some(&catalog), cwd.as_deref(), &roster, Some(&seat.name), task.as_deref(), None)?;

    let pane = cmux_core::state::Workspace::fresh_pane_ids(1).remove(0);
    // On a remote, its files are sent before its pane opens
    // (`open_remote_agent` says why), and its source looked for first, so a
    // gone one leaves no files there that nothing starts.
    let sent = match &there {
        Some((there, dir)) => {
            if !state.workspace.lock().unwrap().has_pane(&source) {
                return Err(format!("no pane {source}"));
            }
            Some((there, send_remote_launch(there, &pane, dir, &launch, task.as_deref())?))
        }
        None => None,
    };
    {
        let mut ws = state.workspace.lock().unwrap();
        ws.split_pane_as(&source, SplitDir::Row, pane.clone()).ok_or_else(|| format!("no pane {source}"))?;
        if let Some(t) = ws.tab_mut(&tab).and_then(|t| t.team.as_mut()) {
            t.members.push(TeamSeat { name: seat.name.clone(), role, pane: pane.clone(), lead: false });
        }
    }
    match sent {
        Some((there, sent)) => {
            if let Err(e) = start_remote_launched(&app, &state, there, &pane, sent) {
                // Its pane went as if never opened: its seat goes with it.
                if let Some(t) = state.workspace.lock().unwrap().tab_mut(&tab).and_then(|t| t.team.as_mut()) {
                    t.members.retain(|s| s.pane != pane);
                }
                return Err(e);
            }
        }
        None => mark_launched(state.meta.lock().unwrap().entry(pane.clone()).or_default(), launch, cwd),
    }
    emit_workspace(&app);
    if let Some(task) = &task {
        crate::tasks::given(&app, cmux_protocol::TaskSource::AgentNew, from, &pane, task, None, title);
    }
    Ok(pane)
}

/// What `team restart` or `team clear` did for each member it was asked
/// about.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Restarted {
    pub name: String,
    pub pane: String,
    /// Restarted: "restarted", "reopened", "resumed", or why not:
    /// "running", "busy", or one of `resume_running`'s. Cleared: see
    /// `team_clear`.
    pub outcome: String,
    /// Why it was not done, in words: for every member it was not, but one
    /// left "running" because nothing asked to resume it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// Starts again the members of `pane_id`'s team (`members` by name, all
/// when empty) whose agent exited — typed into its shell, when that shell
/// is idle — or whose pane was closed — in a new pane beside a teammate.
/// A running member is left alone — or, with `resume`, ended and started
/// again in its pane, on its conversation ([`resume_running`]), `force`
/// even at work or waiting on a person. Not on a remote yet.
///
/// On a team running on a remote, a member runs while its pane's ssh
/// does: its agent is never seen here. One that exited, or whose pane was
/// closed, gets a fresh pane, started on the remote again ("reopened"):
/// in its old pane's place, which then closes, else beside a teammate
/// still in the tab. Not rerun in its old pane, because a remote pane runs
/// again only on a keypress and nothing of ours types into it. Every
/// member's files are sent before any pane opens, so a restart that cannot
/// start opens nothing. A member whose pane is reconnecting (no terminal
/// here between its tries) reads as exited too: it gets a fresh agent,
/// and its old one, still running there, is ended with its old pane.
#[tauri::command(async)]
pub fn team_restart(
    app: AppHandle,
    state: State<'_, AppState>,
    members: Vec<String>,
    pane_id: Option<String>,
    resume: bool,
    force: bool,
) -> Result<Vec<Restarted>, String> {
    let (tab, run) = team_here(&state, pane_id.as_deref())?;
    if let Some(unknown) = members.iter().find(|m| !run.members.iter().any(|s| &&s.name == m)) {
        return Err(format!("no member `{unknown}` in team `{}`", run.name));
    }
    let wanted: Vec<&TeamSeat> = run
        .members
        .iter()
        .filter(|s| members.is_empty() || members.contains(&s.name))
        .collect();
    let cwd = restart_cwd(&state, &run, pane_id.as_deref());
    let catalog = cmux_core::roles::catalog(cwd.as_deref().map(std::path::Path::new));
    if let Some(remote) = &run.remote {
        if resume {
            return Err(format!(
                "team `{}` runs on {}, where Mirador cannot resume a member yet: `team restart` without --resume starts its stopped ones",
                run.name, remote.host
            ));
        }
        return restart_on_remote(&app, &state, &tab, &run, remote, wanted, cwd.as_deref(), &catalog);
    }
    // One at a time: two would each end what the other just started.
    static RESUMING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one_at_a_time = resume.then(|| RESUMING.lock().unwrap_or_else(|e| e.into_inner()));
    #[cfg(unix)]
    let procs = cmux_core::agents::process_table();
    let shell_pids: std::collections::HashMap<String, u32> = state.pty.pids().into_iter().collect();

    let mut out = Vec::new();
    let mut running = Vec::new();
    for seat in &wanted {
        let (in_tab, is_agent) = {
            let ws = state.workspace.lock().unwrap();
            let in_tab = ws
                .tabs
                .iter()
                .find(|t| t.id == tab)
                .is_some_and(|t| cmux_core::layout::contains(&t.root, &seat.pane));
            (in_tab, state.meta.lock().unwrap().get(&seat.pane).is_some_and(|m| m.is_agent()))
        };
        let seat_state = cmux_core::teams::seat_state(in_tab, is_agent);
        let report = |pane: &str, outcome: &str| Restarted {
            name: seat.name.clone(),
            pane: pane.to_string(),
            outcome: outcome.to_string(),
            why: None,
        };
        if seat_state == SeatState::Running {
            if resume {
                running.push(*seat);
            } else {
                out.push(report(&seat.pane, "running"));
            }
            continue;
        }
        // Typing into a shell that is running something types into that.
        #[cfg(unix)]
        if seat_state == SeatState::Exited {
            if let Some(&pid) = shell_pids.get(&seat.pane) {
                if cmux_core::agents::shell_busy(&procs, pid) {
                    let why = "its shell is running something: a command typed there would go to that".to_string();
                    out.push(Restarted { why: Some(why), ..report(&seat.pane, "busy") });
                    continue;
                }
            }
        }
        let me = cmux_core::teams::Seat { name: seat.name.clone(), role: seat.role.clone(), lead: seat.lead };
        let roster = roster_now(&run, &catalog, &me, None, &mira_for_prompt());
        let launch = prepare_launch(Some(&seat.role), cmux_protocol::Harness::Claude, Some(&catalog), cwd.as_deref(), &roster, Some(&seat.name), None, None)
            .map_err(|e| format!("member `{}`: {e}", seat.name))?;

        match seat_state {
            SeatState::Exited => {
                let input = launch.input.clone();
                mark_launched(state.meta.lock().unwrap().entry(seat.pane.clone()).or_default(), launch, cwd.clone());
                // A shell already printing takes it now; one not yet spawned
                // (a tab never shown since the restart) types it on its
                // first output, like a restored agent.
                if shell_pids.contains_key(&seat.pane) {
                    if let Some(m) = state.meta.lock().unwrap().get_mut(&seat.pane) {
                        m.startup_input = None;
                    }
                    state.pty.write(&seat.pane, format!("{input}\r").as_bytes())?;
                }
                out.push(report(&seat.pane, "restarted"));
            }
            SeatState::Closed => {
                // Beside a teammate still there, else wherever the tab's
                // focus is; the seat follows its new pane.
                let pane = {
                    let mut ws = state.workspace.lock().unwrap();
                    let Some(t) = ws.tabs.iter().find(|t| t.id == tab) else {
                        return Err("the team's tab has closed".into());
                    };
                    let beside = run
                        .members
                        .iter()
                        .map(|s| s.pane.clone())
                        .find(|p| cmux_core::layout::contains(&t.root, p))
                        .unwrap_or_else(|| t.focused.clone());
                    let pane = ws.split_pane(&beside, SplitDir::Row).ok_or("could not split the team's tab")?;
                    if let Some(s) = ws
                        .tab_mut(&tab)
                        .and_then(|t| t.team.as_mut())
                        .and_then(|r| r.members.iter_mut().find(|s| s.name == seat.name))
                    {
                        s.pane = pane.clone();
                    }
                    pane
                };
                mark_launched(state.meta.lock().unwrap().entry(pane.clone()).or_default(), launch, cwd.clone());
                out.push(report(&pane, "reopened"));
            }
            SeatState::Running => unreachable!(),
        }
    }
    emit_workspace(&app);
    // Last: the caller's own pane may be among them, and an error above
    // must reach it.
    out.extend(resume_running(&app, &state, &run, &running, pane_id.as_deref(), &catalog, force));
    out.sort_by_key(|r| wanted.iter().position(|s| s.name == r.name));
    Ok(out)
}

/// How long the members being restarted have to end. A closed terminal is
/// killed after 1.5 s; an agent may take a few more to save and leave.
const END_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Ends the `running` members of `run` and starts each again in its pane,
/// on its conversation: "resumed", or "restarted" when it had none yet.
/// How each starts again is worked out before any is ended, so one that
/// cannot is left as it is: "needs you" or "not running" (as `team clear`
/// says them), "working", "no conversation", "cannot start". One that
/// would not end is "did not end", and not started: two processes on one
/// conversation write over each other.
///
/// The pane stays, with its seat, its cards, its scrollback and the
/// messages queued for it; only its process is new. `caller`'s own pane
/// may be one of them: its `mira` ends with it, and this goes on.
fn resume_running(
    app: &AppHandle,
    state: &State<'_, AppState>,
    run: &TeamRun,
    running: &[&TeamSeat],
    caller: Option<&str>,
    catalog: &cmux_protocol::RoleCatalog,
    force: bool,
) -> Vec<Restarted> {
    use cmux_core::state::AgentRestart;
    use cmux_protocol::AgentStatus;
    if running.is_empty() {
        return Vec::new();
    }
    let report = |seat: &TeamSeat, outcome: &str, why: Option<String>| Restarted {
        name: seat.name.clone(),
        pane: seat.pane.clone(),
        outcome: outcome.to_string(),
        why,
    };
    let mut out = Vec::new();
    let mut ready = Vec::new();
    for &seat in running {
        let again = crate::handoff::undisturbed(app, &seat.pane, caller == Some(seat.pane.as_str()), force, "restart").and_then(|a| {
            let status = if a.at_work { Some(AgentStatus::Working) } else { a.status };
            cmux_core::handoff::can_end(status, force).map_err(|e| ("working", e))?;
            let me = cmux_core::teams::Seat { name: seat.name.clone(), role: seat.role.clone(), lead: seat.lead };
            let roster = roster_now(run, catalog, &me, None, &mira_for_prompt());
            crate::checkpoints::start_again(state, seat, catalog, &roster)
        });
        match again {
            Ok(again) => ready.push((seat, again)),
            Err((outcome, why)) => out.push(report(seat, outcome, Some(why))),
        }
    }

    // A moment has passed since the first was looked at: one that went to
    // work or asked something meanwhile is left alone after all.
    let agents = cmux_core::agents::panes_running_agents(&cmux_core::agents::process_table(), &state.pty.pids());
    let mut ending = Vec::new();
    for (seat, again) in ready {
        let mut meta = state.meta.lock().unwrap();
        let Some(m) = meta.get_mut(&seat.pane) else {
            out.push(report(seat, "not running", Some("its pane was closed".into())));
            continue;
        };
        let status = m.status();
        let refused = cmux_core::handoff::can_receive(status, force)
            .map_err(|e| ("needs you", e))
            .and_then(|()| cmux_core::handoff::can_end(status, force).map_err(|e| ("working", e)));
        if let Err((outcome, why)) = refused {
            out.push(report(seat, outcome, Some(why)));
            continue;
        }
        m.agent_restart = Some(AgentRestart::Ending);
        let pid = agents.get(&seat.pane).map(|a| a.pid).or(m.agent_pid);
        let cut = matches!(status, Some(AgentStatus::Working | AgentStatus::NeedsYou));
        ending.push((seat, again, pid, cut));
    }
    for (seat, ..) in &ending {
        let _ = state.pty.close(&seat.pane);
    }
    let left = wait_ended(state, &ending.iter().map(|(seat, _, pid, _)| (seat.pane.as_str(), *pid)).collect::<Vec<_>>());

    let mut started = Vec::new();
    for (seat, again, pid, cut) in ending {
        // Its turn went with it, and nothing else says so: its hooks and
        // the poller are not heard while it is being restarted.
        if cut && !state.pty.is_running(&seat.pane) {
            let end = cmux_protocol::TurnEnd::Exited;
            crate::tasks::record(app, cmux_protocol::TaskEventKind::TurnEnded { pane: seat.pane.clone(), end });
        }
        let mut meta = state.meta.lock().unwrap();
        let Some(m) = meta.get_mut(&seat.pane) else {
            out.push(report(seat, "not running", Some("its pane was closed meanwhile".into())));
            continue;
        };
        if left.contains(&seat.pane) {
            let kept = m.agent_session.clone().map(|s| format!("; its conversation is {s}")).unwrap_or_default();
            let why = if state.pty.is_running(&seat.pane) {
                m.agent_restart = None;
                "its terminal would not close".to_string()
            } else {
                // Its pane is a dead terminal now, no longer an agent's.
                m.clear_agent();
                match pid {
                    Some(pid) => format!("its terminal closed, but its process ({pid}) had not ended after {} s{kept}", END_LIMIT.as_secs()),
                    None => format!("its terminal closed, but its session holder had not ended after {} s{kept}", END_LIMIT.as_secs()),
                }
            };
            out.push(report(seat, "did not end", Some(why)));
            continue;
        }
        out.push(report(seat, if again.resumed { "resumed" } else { "restarted" }, None));
        crate::checkpoints::mark_again(m, again);
        // A key pressed just now may have started a shell there already,
        // its first output gone by: the line goes to it, once.
        let typed = state.pty.is_running(&seat.pane).then(|| m.startup_input.take()).flatten();
        drop(meta);
        if let Some(line) = typed {
            let _ = state.pty.write(&seat.pane, format!("{line}\r").as_bytes());
        }
        started.push(&seat.pane);
    }
    if !out.is_empty() {
        state.session_dirty.store(true, std::sync::atomic::Ordering::Relaxed);
        emit_workspace(app);
    }
    // Its terminal attaches again, which starts its shell.
    for pane in started {
        let _ = app.emit("pane-restart", serde_json::json!({ "pane_id": pane }));
    }
    out
}

/// Waits, for [`END_LIMIT`] at most, until each pane told to close has
/// exited — the page told so, by `pane_exit_hook` — its holder is gone and
/// so is its agent, `pid`: an interactive shell runs it in a process group
/// of its own, which can outlive the shell's. The panes of those that are
/// not.
fn wait_ended(state: &AppState, panes: &[(&str, Option<u32>)]) -> std::collections::HashSet<String> {
    use cmux_core::state::AgentRestart;
    let deadline = std::time::Instant::now() + END_LIMIT;
    let mut left = panes.to_vec();
    loop {
        let late = std::time::Instant::now() >= deadline;
        left.retain(|(pane, _)| {
            let ended = state.meta.lock().unwrap().get(*pane).is_none_or(|m| m.agent_restart == Some(AgentRestart::Ended));
            // Late, a pane that exited by itself just before it was told to
            // close, which the hook then did not mark, and a socket file a
            // dead holder left behind, are taken for what they are.
            let exited = ended || (late && !state.pty.is_running(pane));
            let no_holder = if late { !cmux_core::hold::is_alive(pane) } else { cmux_core::hold::is_gone(pane) };
            !(exited && no_holder)
        });
        // Asked only once the terminals are closed: it runs `ps`.
        if left.is_empty() || late {
            let procs = cmux_core::agents::process_table();
            let alive = panes.iter().filter(|(_, pid)| pid.is_some_and(|pid| procs.iter().any(|p| p.pid == pid)));
            let still: std::collections::HashSet<String> = alive.chain(&left).map(|(pane, _)| pane.to_string()).collect();
            if still.is_empty() || late {
                return still;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// [`team_restart`] for a team running on a remote.
#[allow(clippy::too_many_arguments)]
fn restart_on_remote(
    app: &AppHandle,
    state: &State<'_, AppState>,
    tab: &str,
    run: &TeamRun,
    remote: &TeamRemote,
    wanted: Vec<&TeamSeat>,
    cwd: Option<&str>,
    catalog: &cmux_protocol::RoleCatalog,
) -> Result<Vec<Restarted>, String> {
    let report = |seat: &TeamSeat, pane: &str, outcome: &str| Restarted {
        name: seat.name.clone(),
        pane: pane.to_string(),
        outcome: outcome.to_string(),
        why: None,
    };
    let mut out = Vec::new();
    let mut gone = Vec::new();
    for seat in wanted {
        if state.pty.is_running(&seat.pane) {
            out.push(report(seat, &seat.pane, "running"));
        } else {
            gone.push(seat);
        }
    }
    if gone.is_empty() {
        return Ok(out);
    }

    let there = reach_remote(&remote.host)?;
    let panes = cmux_core::state::Workspace::fresh_pane_ids(gone.len());
    let mut sent = Vec::new();
    for (seat, pane) in gone.iter().zip(&panes) {
        let member = |e: String| format!("member `{}`: {e}", seat.name);
        let me = cmux_core::teams::Seat { name: seat.name.clone(), role: seat.role.clone(), lead: seat.lead };
        let roster = roster_now(run, catalog, &me, None, &there.mira);
        let launch = prepare_launch(Some(&seat.role), cmux_protocol::Harness::Claude, Some(catalog), cwd, &roster, Some(&seat.name), None, None)
            .map_err(member)?;
        sent.push(send_remote_launch(&there, pane, &remote.dir, &launch, None).map_err(member)?);
    }

    let mut killed = Vec::new();
    let mut runs = Vec::new();
    for ((seat, pane), sent) in gone.iter().zip(&panes).zip(sent) {
        {
            let mut ws = state.workspace.lock().unwrap();
            let Some(t) = ws.tabs.iter().find(|t| t.id == tab) else {
                return Err("the team's tab has closed".into());
            };
            let teammates = t.team.iter().flat_map(|r| &r.members).map(|s| s.pane.clone());
            let beside = std::iter::once(seat.pane.clone())
                .chain(teammates)
                .find(|p| cmux_core::layout::contains(&t.root, p))
                .unwrap_or_else(|| t.focused.clone());
            ws.split_pane_as(&beside, SplitDir::Row, pane.clone()).ok_or("could not split the team's tab")?;
            if let Some(s) = ws
                .tab_mut(tab)
                .and_then(|t| t.team.as_mut())
                .and_then(|r| r.members.iter_mut().find(|s| s.name == seat.name))
            {
                s.pane = pane.clone();
            }
            // The old pane makes way. A member only reconnecting still has
            // its agent running there: kill_panes ends it, below.
            killed.extend(ws.close_pane(&seat.pane));
        }
        runs.push(sent.run.clone());
        mark_remote_launched(state.meta.lock().unwrap().entry(pane.clone()).or_default(), &there, sent);
    }
    // Every member marked before any starts, so each first hook finds its
    // pane. A member that cannot start loses its fresh pane, and its seat
    // stays on that closed pane: the next restart reopens it, as for any
    // member whose pane was closed. The others run on.
    let mut failed = Vec::new();
    for ((seat, pane), run) in gone.iter().zip(&panes).zip(&runs) {
        match start_remote_agent(&there, pane, run) {
            Ok(()) => out.push(report(seat, pane, "reopened")),
            Err(e) => {
                killed.extend(state.workspace.lock().unwrap().close_pane(pane));
                failed.push(format!("member `{}`: {e}", seat.name));
            }
        }
    }
    crate::commands::kill_panes(app, state, &killed);
    emit_workspace(app);
    if !failed.is_empty() {
        let started: Vec<&str> = out.iter().filter(|r| r.outcome == "reopened").map(|r| r.name.as_str()).collect();
        return Err(format!(
            "{}; started again: {}",
            failed.join("; "),
            if started.is_empty() { "none".to_string() } else { started.join(", ") }
        ));
    }
    Ok(out)
}

/// Starts every running member of `pane_id`'s team on a new conversation,
/// as `agent clear` does one: its teammates first and the lead last, so a
/// lead that runs this clears itself only once the others are done.
/// `outcome` is "cleared", or why not: "not running", "needs you" (asking
/// a person, or showing a menu), "no harness" — with `why` in words.
#[tauri::command(async)]
pub fn team_clear(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: Option<String>,
    force: bool,
) -> Result<Vec<Restarted>, String> {
    let (tab, run) = team_here(&state, pane_id.as_deref())?;
    let mut seats: Vec<&TeamSeat> = run.members.iter().collect();
    seats.sort_by_key(|s| s.lead);
    Ok(seats
        .into_iter()
        .map(|seat| {
            let in_tab = {
                let ws = state.workspace.lock().unwrap();
                ws.tabs.iter().find(|t| t.id == tab).is_some_and(|t| cmux_core::layout::contains(&t.root, &seat.pane))
            };
            let cleared = if !in_tab {
                Err(("not running", "its pane is not in the team's tab".to_string()))
            } else {
                crate::handoff::clear_pane(&app, &seat.pane, Some(seat.pane.as_str()) == pane_id.as_deref(), force)
            };
            let (outcome, why) = match cleared {
                Ok(()) => ("cleared", None),
                Err((outcome, why)) => (outcome, Some(why)),
            };
            Restarted { name: seat.name.clone(), pane: seat.pane.clone(), outcome: outcome.to_string(), why }
        })
        .collect())
}
