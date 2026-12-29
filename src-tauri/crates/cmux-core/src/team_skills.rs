//! The skills a team start sets up in a project: those its installed
//! copy carries (`<teams dir>/<team>/skills/<skill>/`, as `team install`
//! writes them) that a role of its members names, copied into the
//! project's `.claude/skills/`, where Claude Code finds them.
//!
//! Only a named skill is offered: one in `.claude/skills/` is open to
//! every Claude Code session in the project, not just the team's. A
//! plugin's skill (`plugin:skill`) and `requiredSkills` are never set up.
//! A member whose role names a skill Claude Code cannot see does not
//! start: its settings are refused (`role_limits::settings`). Nothing is
//! deleted, and nothing is written through a link. Nor is anything set
//! up in the home or a Claude Code account's folder, where
//! `.claude/skills` is the person's own, every project's.
//!
//! The person's answer is remembered per project and team, for as long
//! as the team's skills are the ones answered about. An add always is.
//! A skip is only once each skill is in the project or in an account's
//! own skills: before that, a member naming one cannot start, and a
//! remembered skip would fail every later start the same way unasked.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use cmux_protocol::{RoleCatalog, RoleSource, SkillAsked, SkillAskedState, SkillFileAsked, TeamSkillsQuestion};
use serde::{Deserialize, Serialize};

use crate::roles::is_name;
use crate::team_bundle::SkillFile;

/// A diff longer than this is cut, and says so.
const MAX_DIFF_LINES: usize = 200;

/// What a team start would set up in a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillsPlan {
    /// The start's repository root, else its directory.
    pub project: PathBuf,
    pub team: String,
    /// In name order.
    pub skills: Vec<PlannedSkill>,
    /// Of the team's files of these skills: an answer is remembered
    /// with it, and holds only while it is the same.
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedSkill {
    pub name: String,
    pub state: SkillState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillState {
    /// No `.claude/skills/<skill>/` in the project.
    Missing,
    /// Every file of the team's copy is there, with the same bytes.
    Same,
    /// What applying it would write.
    Differs(Vec<SkillDifference>),
    /// A link on the way, or a file where a folder goes: never written.
    Refused(String),
}

/// A file of the team's copy the project lacks or has otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillDifference {
    /// Within the skill's folder: `scripts/fill.py`.
    pub file: String,
    pub missing: bool,
    /// Unified, from the project's to the team's, when both are text.
    pub diff: Option<String>,
}

pub use cmux_protocol::SkillsAnswer as Answer;

/// What a team start asks about, and the answer given before, if it
/// still holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillsForStart {
    pub plan: SkillsPlan,
    pub remembered: Option<Answer>,
}

fn answers_path() -> PathBuf {
    crate::session::data_dir().join("team-skills.json")
}

/// Each Claude Code account's folder, whose `skills` are the person's
/// own, for every project. The first is always `~/.claude`, so the home
/// is one too, as the project holding it.
fn personal_dirs() -> Vec<PathBuf> {
    crate::claude_integration::accounts()
}

/// Whether a skill new to the project is one the members' Claude Code
/// loads anyway, by the names `seen` gives: the inventory a launch checks
/// a role against (`role_limits::probe` in the start's directory). That
/// probe starts `claude`, so `seen` is called only for such a skill, and
/// once.
fn yours_by(seen: impl FnOnce() -> Vec<String>) -> impl Fn(&str) -> bool {
    let seen = std::cell::LazyCell::new(seen);
    move |name| seen.iter().any(|s| crate::role_limits::names_skill(s, name))
}

/// `project` is one of `personal`, or holds one as its `.claude`.
fn is_personal(project: &Path, personal: &[PathBuf]) -> bool {
    let same = |a: &Path, b: &Path| a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b);
    personal.iter().any(|p| same(project, p) || same(&project.join(".claude"), p))
}

/// The skills team `team` of `catalog` would set up for a start in `cwd`.
pub fn skills_for_start(catalog: &RoleCatalog, team: &str, cwd: &Path) -> Result<SkillsForStart, String> {
    skills_for_start_in(catalog, team, cwd, &answers_path(), &personal_dirs())
}

fn skills_for_start_in(
    catalog: &RoleCatalog,
    team: &str,
    cwd: &Path,
    answers: &Path,
    personal: &[PathBuf],
) -> Result<SkillsForStart, String> {
    let (plan, _) = plan_of(catalog, team, cwd, personal)?;
    let remembered = read_answers(answers)
        .into_iter()
        .find(|a| a.project == plan.project && a.team == plan.team && a.fingerprint == plan.fingerprint)
        .map(|a| a.answer);
    Ok(SkillsForStart { plan, remembered })
}

/// What a start of `team` in `cwd` must ask about its skills before it
/// starts: none when every skill it sets up is there already, or when a
/// remembered answer holds. A remembered add never counts while a skill
/// differs from the team's: that may be the person's own edits, which an
/// add would replace.
/// `seen` lists the skills the members' Claude Code would load, none
/// when it cannot say: see [`yours_by`].
pub fn question(catalog: &RoleCatalog, team: &str, cwd: &Path, seen: impl FnOnce() -> Vec<String>) -> Option<TeamSkillsQuestion> {
    question_in(catalog, team, cwd, &answers_path(), &personal_dirs(), &yours_by(seen))
}

fn question_in(
    catalog: &RoleCatalog,
    team: &str,
    cwd: &Path,
    answers: &Path,
    personal: &[PathBuf],
    yours: &dyn Fn(&str) -> bool,
) -> Option<TeamSkillsQuestion> {
    match needed(catalog, team, cwd, answers, personal, yours) {
        Need::Ask(question) => Some(question),
        Need::Nothing | Need::Answered(_) => None,
    }
}

/// Sets up the skills a start of `team` in `cwd` needs, by `given`, else
/// a remembered answer as [`question`] takes one; the answer given is
/// remembered. Refused, with the question as text, when it needs an
/// answer and has none; and refused when adding them meets a link or a
/// team copy that cannot be read. Run before the start opens a pane.
/// `seen` as for [`question`].
pub fn decide(
    catalog: &RoleCatalog,
    team: &str,
    cwd: &Path,
    given: Option<Answer>,
    seen: impl FnOnce() -> Vec<String>,
) -> Result<(), String> {
    decide_in(catalog, team, cwd, given, &answers_path(), &personal_dirs(), &yours_by(seen))
}

fn decide_in(
    catalog: &RoleCatalog,
    team: &str,
    cwd: &Path,
    given: Option<Answer>,
    answers: &Path,
    personal: &[PathBuf],
    yours: &dyn Fn(&str) -> bool,
) -> Result<(), String> {
    let answer = match (needed(catalog, team, cwd, answers, personal, yours), given) {
        (Need::Nothing, _) => return Ok(()),
        (_, Some(given)) => given,
        (Need::Answered(remembered), None) => remembered,
        (Need::Ask(question), None) => return Err(question_text(&question)),
    };
    let (plan, _) = match (plan_of(catalog, team, cwd, personal), answer) {
        (Ok(plan), _) => plan,
        (Err(_), Answer::Skip) => return Ok(()),
        (Err(e), Answer::Add) => return Err(format!("team `{team}`'s skills cannot be added: {e}")),
    };
    if answer == Answer::Add {
        let refused: Vec<String> = plan
            .skills
            .iter()
            .filter_map(|s| match &s.state {
                SkillState::Refused(why) => Some(format!("skill `{}`: {why}", s.name)),
                _ => None,
            })
            .collect();
        if !refused.is_empty() {
            return Err(format!("team `{team}`'s skills cannot be added: {}", refused.join("; ")));
        }
        let chosen: Vec<String> = plan.skills.iter().filter(|s| s.state != SkillState::Same).map(|s| s.name.clone()).collect();
        apply_in(catalog, team, cwd, &chosen, personal)?;
    }
    // A skill new to the project fails the start of a member naming it,
    // unless the person has it elsewhere: remembered, a skip would fail
    // every later start that way without asking again.
    if answer == Answer::Skip && plan.skills.iter().any(|s| s.state == SkillState::Missing && !yours(&s.name)) {
        return Ok(());
    }
    remember_in(&plan, answer, answers)
}

enum Need {
    /// Every skill is there, or there are none.
    Nothing,
    /// A remembered answer holds.
    Answered(Answer),
    Ask(TeamSkillsQuestion),
}

fn needed(catalog: &RoleCatalog, team: &str, cwd: &Path, answers: &Path, personal: &[PathBuf], yours: &dyn Fn(&str) -> bool) -> Need {
    let start = match skills_for_start_in(catalog, team, cwd, answers, personal) {
        Ok(start) => start,
        Err(e) => {
            let project = cwd.to_str().and_then(crate::git::find_repo_root).unwrap_or_else(|| cwd.to_path_buf());
            return Need::Ask(TeamSkillsQuestion {
                team: team.into(),
                project: project.to_string_lossy().into_owned(),
                skills: Vec::new(),
                problem: Some(e),
            });
        }
    };
    let asked: Vec<SkillAsked> = start
        .plan
        .skills
        .iter()
        .filter_map(|s| {
            let asked = |state, files, problem| SkillAsked { name: s.name.clone(), state, files, problem, yours: false };
            match &s.state {
                SkillState::Same => None,
                SkillState::Missing => {
                    Some(SkillAsked { yours: yours(&s.name), ..asked(SkillAskedState::Missing, Vec::new(), None) })
                }
                SkillState::Refused(why) => Some(asked(SkillAskedState::Refused, Vec::new(), Some(why.clone()))),
                SkillState::Differs(files) => Some(asked(
                    SkillAskedState::Differs,
                    files.iter().map(|f| SkillFileAsked { file: f.file.clone(), missing: f.missing, diff: f.diff.clone() }).collect(),
                    None,
                )),
            }
        })
        .collect();
    if asked.is_empty() {
        return Need::Nothing;
    }
    // A remembered add would replace the person's edits, or be refused
    // for a link: asked again, so a skip stays at hand.
    let unsafe_add = asked.iter().any(|s| matches!(s.state, SkillAskedState::Differs | SkillAskedState::Refused));
    // A skip remembered while every skill was there, and one gone since:
    // a member naming it may not start now, so asked again.
    let missing = asked.iter().any(won_t_start);
    let question = TeamSkillsQuestion {
        team: team.into(),
        project: start.plan.project.to_string_lossy().into_owned(),
        skills: asked,
        problem: None,
    };
    match start.remembered {
        Some(Answer::Add) if unsafe_add => Need::Ask(question),
        Some(Answer::Skip) if missing => Need::Ask(question),
        Some(remembered) => Need::Answered(remembered),
        None => Need::Ask(question),
    }
}

/// A skill new to the project and not the person's own: a member whose
/// role names it fails to start without it.
fn won_t_start(s: &SkillAsked) -> bool {
    s.state == SkillAskedState::Missing && !s.yours
}

/// The question as a start's refusal says it: each skill and what the
/// project has of it, the diffs, and how to answer.
pub fn question_text(q: &TeamSkillsQuestion) -> String {
    let mut out = vec![format!("team `{}` brings skills for {}/.claude/skills:", q.team, q.project)];
    if let Some(problem) = &q.problem {
        out.push(format!("  they cannot be added: {problem}"));
    }
    for s in &q.skills {
        match s.state {
            SkillAskedState::Missing => out.push(format!("  {}: new", s.name)),
            SkillAskedState::Refused => out.push(format!("  {}: refused, {}", s.name, s.problem.as_deref().unwrap_or_default())),
            SkillAskedState::Differs => {
                out.push(format!("  {}: differs, {} file(s)", s.name, s.files.len()));
                for f in &s.files {
                    match (&f.diff, f.missing) {
                        (_, true) => out.push(format!("    {}: not in the project", f.file)),
                        (Some(diff), false) => {
                            out.push(format!("    {}:", f.file));
                            out.extend(diff.lines().map(|l| format!("      {l}")));
                        }
                        (None, false) => out.push(format!("    {}: differs (not text)", f.file)),
                    }
                }
            }
        }
    }
    out.push(
        "Start it again with --skills add to set them up in the project (the team's files replace those that differ), \
         or --skills skip to start without them. An add is remembered, and a skip once each skill is in the project or your own skills."
            .into(),
    );
    if q.skills.iter().any(won_t_start) {
        out.push("Without them, a member whose role names a skill you don't have elsewhere won't start.".into());
    }
    out.join("\n")
}

/// Writes the team's files of the skills `chosen` into the project's
/// `.claude/skills/`, as a plan made now finds them: a missing file
/// added, a differing one replaced, nothing removed. Answers the paths
/// written.
pub fn apply(catalog: &RoleCatalog, team: &str, cwd: &Path, chosen: &[String]) -> Result<Vec<PathBuf>, String> {
    apply_in(catalog, team, cwd, chosen, &personal_dirs())
}

fn apply_in(catalog: &RoleCatalog, team: &str, cwd: &Path, chosen: &[String], personal: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let (plan, files) = plan_of(catalog, team, cwd, personal)?;
    let mut written = Vec::new();
    for name in chosen {
        let Some(skill) = plan.skills.iter().find(|s| &s.name == name) else {
            return Err(format!("team `{team}` sets up no skill `{name}` here"));
        };
        if let SkillState::Refused(why) = &skill.state {
            return Err(why.clone());
        }
    }
    for f in files.iter().filter(|f| chosen.contains(&f.skill)) {
        let path = in_project(&plan.project, f);
        if std::fs::read(&path).is_ok_and(|there| there == f.bytes) {
            continue;
        }
        write_file(&plan.project, &path, &f.bytes)?;
        written.push(path);
    }
    Ok(written)
}

/// Remembers `answer` for the plan's project and team, with its
/// fingerprint: asked again once the team's skills change.
pub fn remember(plan: &SkillsPlan, answer: Answer) -> Result<(), String> {
    remember_in(plan, answer, &answers_path())
}

fn remember_in(plan: &SkillsPlan, answer: Answer, answers: &Path) -> Result<(), String> {
    let mut all = read_answers(answers);
    all.retain(|a| !(a.project == plan.project && a.team == plan.team));
    all.push(Remembered { project: plan.project.clone(), team: plan.team.clone(), answer, fingerprint: plan.fingerprint.clone() });
    let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())? + "\n";
    crate::session::atomic_write(answers, text.as_bytes()).map_err(|e| format!("{}: {e}", answers.display()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Remembered {
    project: PathBuf,
    team: String,
    answer: Answer,
    fingerprint: String,
}

/// None remembered when the file is missing or unreadable: the person is
/// only asked again.
fn read_answers(path: &Path) -> Vec<Remembered> {
    std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// The plan, and the team's files of the skills it offers. Refused when
/// there are some and the project is one of `personal`.
fn plan_of(catalog: &RoleCatalog, team: &str, cwd: &Path, personal: &[PathBuf]) -> Result<(SkillsPlan, Vec<SkillFile>), String> {
    let t = catalog.teams.iter().find(|t| t.name == team).ok_or_else(|| format!("no team `{team}`"))?;
    let named: BTreeSet<&str> = t
        .members
        .iter()
        .filter_map(|m| catalog.roles.iter().find(|r| r.name == m.role))
        .flat_map(|r| r.skills.iter().flatten())
        .map(String::as_str)
        .filter(|s| is_name(s))
        .collect();
    let project = cwd.to_str().and_then(crate::git::find_repo_root).unwrap_or_else(|| cwd.to_path_buf());
    // A built-in team's path names no file on disk: read against the
    // process's directory, it could find any folder there.
    let team_file = Path::new(&t.path);
    let installed = t.source != RoleSource::Builtin && team_file.is_absolute();
    let teams_dir = team_file.parent().unwrap_or(Path::new(""));
    let carried = installed && std::fs::symlink_metadata(teams_dir.join(team).join("skills")).is_ok();
    let files: Vec<SkillFile> = if named.is_empty() || !carried {
        Vec::new()
    } else {
        crate::shop::skill_files(teams_dir, team)
            .map_err(|problems| format!("team `{team}`'s skills in {}: {}", teams_dir.display(), problems.join("; ")))?
            .into_iter()
            .filter(|f| named.contains(f.skill.as_str()))
            .collect()
    };
    if !files.is_empty() && is_personal(&project, personal) {
        return Err(format!(
            "{}/.claude/skills holds your own skills, for every project: start the team in a project to set its skills up there",
            project.display()
        ));
    }
    let names: BTreeSet<&str> = files.iter().map(|f| f.skill.as_str()).collect();
    let skills = names
        .into_iter()
        .map(|name| {
            let of: Vec<&SkillFile> = files.iter().filter(|f| f.skill == name).collect();
            PlannedSkill { name: name.into(), state: state_of(&project, name, &of) }
        })
        .collect();
    let plan = SkillsPlan { project, team: team.into(), skills, fingerprint: fingerprint(&files) };
    Ok((plan, files))
}

fn in_project(project: &Path, f: &SkillFile) -> PathBuf {
    let mut path = project.join(".claude").join("skills").join(&f.skill);
    path.extend(f.file.split('/'));
    path
}

/// What the project has of skill `name`, whose team files are `files`.
fn state_of(project: &Path, name: &str, files: &[&SkillFile]) -> SkillState {
    for f in files {
        if let Err(why) = no_link_on_the_way(project, &in_project(project, f)) {
            return SkillState::Refused(why);
        }
    }
    if std::fs::symlink_metadata(project.join(".claude").join("skills").join(name)).is_err() {
        return SkillState::Missing;
    }
    let mut differences = Vec::new();
    for f in files {
        let path = in_project(project, f);
        match std::fs::read(&path) {
            Ok(there) if there == f.bytes => {}
            Ok(there) => differences.push(SkillDifference { file: f.file.clone(), missing: false, diff: text_diff(&there, &f.bytes) }),
            Err(_) => differences.push(SkillDifference { file: f.file.clone(), missing: true, diff: None }),
        }
    }
    if differences.is_empty() {
        SkillState::Same
    } else {
        SkillState::Differs(differences)
    }
}

/// Refuses `path`, inside `project`, when anything from `.claude` down to
/// it is there as a link, or as a file where a folder goes or the other
/// way about. The project folder itself is not looked at: it is where
/// the person works, link or not.
fn no_link_on_the_way(project: &Path, path: &Path) -> Result<(), String> {
    let rel = path.strip_prefix(project).map_err(|_| format!("{}: not in {}", path.display(), project.display()))?;
    let parts: Vec<_> = rel.components().collect();
    let mut at = project.to_path_buf();
    for (i, part) in parts.iter().enumerate() {
        at.push(part);
        let Ok(meta) = std::fs::symlink_metadata(&at) else { return Ok(()) };
        let last = i == parts.len() - 1;
        if meta.file_type().is_symlink() {
            return Err(format!("{}: a link, and a skill is never written through one", at.display()));
        }
        if (last && !meta.is_file()) || (!last && !meta.is_dir()) {
            return Err(format!("{}: not a {}", at.display(), if last { "file" } else { "folder" }));
        }
    }
    Ok(())
}

/// Writes `bytes` at `path` in `project`, the folders on the way made one
/// at a time and checked, and the file replaced by a rename, which
/// replaces a link rather than writing through it. The temp file is made
/// new: anything at its name, which a cloned repository could plant as a
/// link, refuses the write and is left as it is.
fn write_file(project: &Path, path: &Path, bytes: &[u8]) -> Result<(), String> {
    no_link_on_the_way(project, path)?;
    let dir = path.parent().expect("a file in a folder");
    let rel = dir.strip_prefix(project).map_err(|_| format!("{}: not in {}", dir.display(), project.display()))?;
    let mut at = project.to_path_buf();
    for part in rel.components() {
        at.push(part);
        match std::fs::create_dir(&at) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if !std::fs::symlink_metadata(&at).is_ok_and(|m| m.is_dir()) {
                    return Err(format!("{}: not a folder", at.display()));
                }
            }
            Err(e) => return Err(format!("{}: {e}", at.display())),
        }
    }
    let name = path.file_name().expect("a file name").to_string_lossy();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::io::Write::write_all(&mut file, bytes).and_then(|()| std::fs::rename(&tmp, path)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

/// A unified diff from `ours` to `theirs` when both are text, cut at
/// [`MAX_DIFF_LINES`]. By git, as the diff pane is, on two scratch files.
fn text_diff(ours: &[u8], theirs: &[u8]) -> Option<String> {
    let text = |b: &[u8]| std::str::from_utf8(b).ok().filter(|t| !t.contains('\0')).is_some();
    if !text(ours) || !text(theirs) {
        return None;
    }
    let dir = std::env::temp_dir().join(format!("mira-skill-diff-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir(&dir).ok()?;
    let diff = (|| {
        std::fs::write(dir.join("project"), ours).ok()?;
        std::fs::write(dir.join("team"), theirs).ok()?;
        let out = crate::proc::command("git")
            .args(["diff", "--no-index", "--no-color", "--no-ext-diff", "--no-textconv", "-U3", "project", "team"])
            .current_dir(&dir)
            .output()
            .ok()?;
        // 1: they differ.
        if out.status.code() != Some(1) {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let lines: Vec<&str> = text.lines().collect();
        let mut diff = lines[..lines.len().min(MAX_DIFF_LINES)].join("\n");
        if lines.len() > MAX_DIFF_LINES {
            diff.push_str(&format!("\n… {} more lines cut", lines.len() - MAX_DIFF_LINES));
        }
        Some(diff)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    diff
}

/// FNV-1a over each file's skill, name and bytes, in order: std's hasher
/// may change between Rust releases, and every answer would be forgotten.
fn fingerprint(files: &[SkillFile]) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for f in files {
        let len = (f.bytes.len() as u64).to_le_bytes();
        for part in [f.skill.as_bytes(), b"\0", f.file.as_bytes(), b"\0", &len, &f.bytes] {
            hash = part.iter().fold(hash, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
        }
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLE: &str = "---\nskills: [pdf, charts, anthropic-skills:xlsx]\n---\nYou work.\n";
    const TEAM: &str = "---\nmembers:\n  - role: dev\n    lead: true\n---\nThe charter.\n";

    struct Setup {
        root: PathBuf,
        global: PathBuf,
        project: PathBuf,
    }

    /// A team `squad` in the config directory, its role naming `pdf` and
    /// `charts`, carrying `pdf` and `unnamed`; and a project with a git
    /// repository, started in from a folder inside it.
    fn setup(name: &str) -> Setup {
        let root = std::env::temp_dir().join(format!("mira-team-skills-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let global = root.join("config");
        for d in ["roles", "teams/squad/skills/pdf/scripts", "teams/squad/skills/unnamed"] {
            std::fs::create_dir_all(global.join(d)).unwrap();
        }
        std::fs::write(global.join("roles/dev.md"), ROLE).unwrap();
        std::fs::write(global.join("teams/squad.md"), TEAM).unwrap();
        std::fs::write(global.join("teams/squad/skills/pdf/SKILL.md"), "# pdf\nRead PDFs.\n").unwrap();
        std::fs::write(global.join("teams/squad/skills/pdf/scripts/fill.sh"), b"\xff\x00binary").unwrap();
        std::fs::write(global.join("teams/squad/skills/unnamed/SKILL.md"), "# unnamed\n").unwrap();
        let project = root.join("project");
        std::fs::create_dir_all(project.join(".git")).unwrap();
        std::fs::create_dir_all(project.join("src/deep")).unwrap();
        Setup { root, global, project }
    }

    impl Setup {
        fn catalog(&self) -> RoleCatalog {
            crate::roles::catalog_in(None, &self.global, &[])
        }
        fn start(&self) -> SkillsForStart {
            skills_for_start_in(&self.catalog(), "squad", &self.project.join("src/deep"), &self.root.join("answers.json"), &[]).unwrap()
        }
        fn skill(&self) -> PathBuf {
            self.project.join(".claude/skills/pdf")
        }
    }

    /// No skill is the members' own.
    fn none(_: &str) -> bool {
        false
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn offers_only_a_carried_skill_a_role_names_in_the_repository() {
        let s = setup("offers");
        let plan = s.start().plan;
        assert_eq!(plan.project, s.project, "the repository's root, not the start's folder");
        assert_eq!(plan.team, "squad");
        // charts is named, not carried; unnamed is carried, not named; the
        // plugin's skill is neither set up nor asked about.
        assert_eq!(plan.skills, [PlannedSkill { name: "pdf".into(), state: SkillState::Missing }]);

        let plain = s.root.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let start = skills_for_start_in(&s.catalog(), "squad", &plain, &s.root.join("answers.json"), &[]).unwrap();
        assert_eq!(start.plan.project, plain, "outside a repository, the folder itself");
    }

    /// A built-in team's path is no file: nothing is read beside it.
    #[test]
    fn a_built_in_team_sets_up_nothing() {
        let s = setup("builtin");
        for change in [
            (|t: &mut cmux_protocol::AgentTeam| t.source = RoleSource::Builtin) as fn(&mut cmux_protocol::AgentTeam),
            |t| t.path = "teams/squad.md".into(),
        ] {
            let mut catalog = s.catalog();
            change(catalog.teams.iter_mut().find(|t| t.name == "squad").unwrap());
            let start = skills_for_start_in(&catalog, "squad", &s.project, &s.root.join("answers.json"), &[]).unwrap();
            assert_eq!(start.plan.skills, Vec::new());
        }
    }

    #[test]
    fn a_skill_is_the_same_or_differs_file_by_file() {
        let s = setup("states");
        let written = apply(&s.catalog(), "squad", &s.project, &["pdf".into()]).unwrap();
        assert_eq!(written, [s.skill().join("SKILL.md"), s.skill().join("scripts").join("fill.sh")]);
        assert_eq!(std::fs::read(s.skill().join("scripts/fill.sh")).unwrap(), b"\xff\x00binary");
        assert!(!s.project.join(".claude/skills/unnamed").exists());
        assert_eq!(s.start().plan.skills[0].state, SkillState::Same);
        assert_eq!(apply(&s.catalog(), "squad", &s.project, &["pdf".into()]).unwrap(), Vec::<PathBuf>::new());

        // A file only the project has is its own.
        std::fs::write(s.skill().join("NOTES.md"), "mine").unwrap();
        assert_eq!(s.start().plan.skills[0].state, SkillState::Same);

        std::fs::write(s.skill().join("SKILL.md"), "# pdf\nRead them.\n").unwrap();
        std::fs::remove_file(s.skill().join("scripts/fill.sh")).unwrap();
        let SkillState::Differs(differences) = &s.start().plan.skills[0].state else { panic!() };
        assert_eq!(differences.len(), 2);
        assert_eq!((differences[0].file.as_str(), differences[0].missing), ("SKILL.md", false));
        let diff = differences[0].diff.as_deref().unwrap();
        assert!(diff.contains("-Read them.\n+Read PDFs."), "{diff}");
        assert_eq!(differences[1], SkillDifference { file: "scripts/fill.sh".into(), missing: true, diff: None });

        let written = apply(&s.catalog(), "squad", &s.project, &["pdf".into()]).unwrap();
        assert_eq!(written.len(), 2);
        assert_eq!(std::fs::read_to_string(s.skill().join("SKILL.md")).unwrap(), "# pdf\nRead PDFs.\n");
        assert_eq!(std::fs::read_to_string(s.skill().join("NOTES.md")).unwrap(), "mine", "nothing is deleted");
        assert!(apply(&s.catalog(), "squad", &s.project, &["unnamed".into()]).unwrap_err().contains("no skill `unnamed`"));
    }

    #[test]
    fn a_long_diff_is_cut() {
        let ours: String = (0..500).map(|i| format!("ours {i}\n")).collect();
        let theirs: String = (0..500).map(|i| format!("theirs {i}\n")).collect();
        let diff = text_diff(ours.as_bytes(), theirs.as_bytes()).unwrap();
        assert_eq!(diff.lines().count(), MAX_DIFF_LINES + 1);
        assert!(diff.ends_with("more lines cut"), "{}", diff.lines().last().unwrap());
        assert_eq!(text_diff(b"\xff", b"x"), None, "not text");
    }

    #[cfg(unix)]
    #[test]
    fn nothing_is_written_through_a_link() {
        let s = setup("link");
        let elsewhere = s.root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, s.project.join(".claude")).unwrap();
        let SkillState::Refused(why) = &s.start().plan.skills[0].state else { panic!() };
        assert!(why.contains("a link"), "{why}");
        assert!(apply(&s.catalog(), "squad", &s.project, &["pdf".into()]).unwrap_err().contains("a link"));
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);

        std::fs::remove_file(s.project.join(".claude")).unwrap();
        std::fs::create_dir_all(s.skill()).unwrap();
        std::os::unix::fs::symlink(elsewhere.join("SKILL.md"), s.skill().join("SKILL.md")).unwrap();
        assert!(matches!(s.start().plan.skills[0].state, SkillState::Refused(_)));
        assert!(apply(&s.catalog(), "squad", &s.project, &["pdf".into()]).is_err());
        assert!(!elsewhere.join("SKILL.md").exists());

        // A link at the temp file's name, which is known ahead.
        std::fs::remove_file(s.skill().join("SKILL.md")).unwrap();
        let planted = elsewhere.join("planted");
        std::os::unix::fs::symlink(&planted, s.skill().join(format!(".SKILL.md.{}.tmp", std::process::id()))).unwrap();
        assert!(apply(&s.catalog(), "squad", &s.project, &["pdf".into()]).is_err());
        assert!(!planted.exists(), "written behind the planted link");
        assert!(!s.skill().join("SKILL.md").exists());
        assert!(std::fs::symlink_metadata(s.skill().join(format!(".SKILL.md.{}.tmp", std::process::id()))).is_ok(), "left as it is");
    }

    /// A start asks until answered, adds or skips by the answer, and
    /// takes a remembered one, but never an add over the person's edits.
    #[test]
    fn a_start_asks_then_goes_by_the_answer() {
        let s = setup("decide");
        let answers = s.root.join("answers.json");
        let decide = |given| decide_in(&s.catalog(), "squad", &s.project, given, &answers, &[], &none);
        let asked = || question_in(&s.catalog(), "squad", &s.project, &answers, &[], &none);

        let err = decide(None).unwrap_err();
        assert!(err.contains("  pdf: new") && err.contains("--skills add") && err.contains("--skills skip"), "{err}");
        assert!(!s.project.join(".claude").exists(), "asking writes nothing");
        let q = asked().unwrap();
        assert_eq!((q.skills.len(), q.skills[0].state, q.project.as_str()), (1, SkillAskedState::Missing, &*s.project.to_string_lossy()));

        // A skip while pdf is new to the project starts this once, and is
        // asked again: a member naming it may not start without it.
        decide(Some(Answer::Skip)).unwrap();
        assert!(!s.project.join(".claude").exists());
        assert!(asked().is_some(), "a skip with a skill missing is not remembered");
        let err = decide(None).unwrap_err();
        assert!(err.contains("a member whose role names a skill you don't have elsewhere won't start"), "{err}");

        decide(Some(Answer::Add)).unwrap();
        assert!(s.skill().join("scripts/fill.sh").exists());
        assert_eq!(asked(), None);

        // The person edits the skill: a remembered add does not replace it.
        std::fs::write(s.skill().join("SKILL.md"), "# pdf\nMine.\n").unwrap();
        let q = asked().unwrap();
        assert_eq!(q.skills[0].state, SkillAskedState::Differs);
        assert!(q.skills[0].files[0].diff.as_deref().unwrap().contains("+Read PDFs."));
        let err = decide(None).unwrap_err();
        assert!(err.contains("pdf: differs, 1 file(s)") && err.contains("      -Mine."), "{err}");
        assert_eq!(std::fs::read_to_string(s.skill().join("SKILL.md")).unwrap(), "# pdf\nMine.\n");
        // A remembered skip holds over it.
        decide(Some(Answer::Skip)).unwrap();
        assert_eq!(asked(), None);
        // Until the skill is gone from the project: then it is asked again.
        let kept = s.root.join("kept-pdf");
        std::fs::rename(s.skill(), &kept).unwrap();
        assert_eq!(asked().map(|q| q.skills[0].state), Some(SkillAskedState::Missing), "a remembered skip with a skill gone");
        std::fs::rename(&kept, s.skill()).unwrap();
        assert_eq!(asked(), None, "back, the skip holds again");
        decide(Some(Answer::Add)).unwrap();
        assert_eq!(std::fs::read_to_string(s.skill().join("SKILL.md")).unwrap(), "# pdf\nRead PDFs.\n");
    }

    /// A skill the project lacks but the members' Claude Code loads
    /// anyway: they start, so a skip is remembered and stays, unwarned.
    /// What counts is what a launch checks a role against, not a folder:
    /// a skill in another account's folder may not be the members'.
    #[test]
    fn a_skill_the_members_claude_code_has_lets_a_skip_be_remembered() {
        let s = setup("yours");
        let answers = s.root.join("answers.json");
        let decide = |given, yours: &dyn Fn(&str) -> bool| decide_in(&s.catalog(), "squad", &s.project, given, &answers, &[], yours);
        let asked = |yours: &dyn Fn(&str) -> bool| question_in(&s.catalog(), "squad", &s.project, &answers, &[], yours);

        // In a second account's folder, and not in what the probe lists.
        let work = s.root.join("work");
        std::fs::create_dir_all(work.join("skills/pdf")).unwrap();
        let elsewhere = || question_in(&s.catalog(), "squad", &s.project, &answers, std::slice::from_ref(&work), &none);
        assert!(!elsewhere().unwrap().skills[0].yours);
        let err = decide_in(&s.catalog(), "squad", &s.project, None, &answers, std::slice::from_ref(&work), &none).unwrap_err();
        assert!(err.contains("won't start"), "{err}");
        decide_in(&s.catalog(), "squad", &s.project, Some(Answer::Skip), &answers, std::slice::from_ref(&work), &none).unwrap();
        assert!(elsewhere().is_some(), "the skip is not remembered");

        // Listed, by the qualified name an account gives it.
        let seen = yours_by(|| vec!["anthropic-skills:pdf".into()]);
        let q = asked(&seen).expect("still offered for an add");
        assert_eq!((q.skills[0].state, q.skills[0].yours), (SkillAskedState::Missing, true));
        let err = decide(None, &seen).unwrap_err();
        assert!(err.contains("  pdf: new") && !err.contains("won't start"), "{err}");
        decide(Some(Answer::Skip), &seen).unwrap();
        assert_eq!(asked(&seen), None, "the skip is remembered, and holds");
        decide(None, &seen).unwrap();
        assert!(!s.project.join(".claude").exists());

        // With every skill in the project, Claude Code is not asked.
        decide(Some(Answer::Add), &seen).unwrap();
        assert_eq!(asked(&yours_by(|| panic!("probed"))), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_refuses_an_add_and_not_a_skip() {
        let s = setup("decide-link");
        let answers = s.root.join("answers.json");
        let elsewhere = s.root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, s.project.join(".claude")).unwrap();
        let decide = |given| decide_in(&s.catalog(), "squad", &s.project, given, &answers, &[], &none);
        assert!(decide(None).unwrap_err().contains("pdf: refused"));
        let err = decide(Some(Answer::Add)).unwrap_err();
        assert!(err.contains("cannot be added: skill `pdf`") && err.contains("a link"), "{err}");
        decide(Some(Answer::Skip)).unwrap();
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);

        // A remembered add, and then a link: asked again, not refused.
        let s = setup("decide-link-later");
        let answers = s.root.join("answers.json");
        let decide = |given| decide_in(&s.catalog(), "squad", &s.project, given, &answers, &[], &none);
        decide(Some(Answer::Add)).unwrap();
        std::fs::rename(s.project.join(".claude"), s.root.join("moved")).unwrap();
        std::os::unix::fs::symlink(s.root.join("moved"), s.project.join(".claude")).unwrap();
        let q = question_in(&s.catalog(), "squad", &s.project, &answers, &[], &none).expect("asked again");
        assert_eq!(q.skills[0].state, SkillAskedState::Refused);
        assert!(decide(None).unwrap_err().contains("pdf: refused"));

        // The team's own copy unreadable: asked, a skip starts, an add is refused.
        let s = setup("decide-unreadable");
        let answers = s.root.join("answers.json");
        std::os::unix::fs::symlink("/etc/hosts", s.global.join("teams/squad/skills/pdf/hosts")).unwrap();
        let decide = |given| decide_in(&s.catalog(), "squad", &s.project, given, &answers, &[], &none);
        assert!(decide(None).unwrap_err().contains("they cannot be added: team `squad`'s skills"));
        assert!(decide(Some(Answer::Add)).unwrap_err().contains("cannot be added"));
        decide(Some(Answer::Skip)).unwrap();
    }

    #[test]
    fn an_answer_holds_while_the_teams_skills_are_the_same() {
        let s = setup("answers");
        let answers = s.root.join("answers.json");
        assert_eq!(s.start().remembered, None);
        remember_in(&s.start().plan, Answer::Skip, &answers).unwrap();
        assert_eq!(s.start().remembered, Some(Answer::Skip));
        remember_in(&s.start().plan, Answer::Add, &answers).unwrap();
        assert_eq!(s.start().remembered, Some(Answer::Add));
        // Another project has its own answer.
        let plain = s.root.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(skills_for_start_in(&s.catalog(), "squad", &plain, &answers, &[]).unwrap().remembered, None);
        // A carried skill no role names is not what was answered about.
        std::fs::write(s.global.join("teams/squad/skills/unnamed/SKILL.md"), "# changed\n").unwrap();
        assert_eq!(s.start().remembered, Some(Answer::Add));
        // An update that changes the team's skills asks again.
        std::fs::write(s.global.join("teams/squad/skills/pdf/SKILL.md"), "# pdf\nv2\n").unwrap();
        assert_eq!(s.start().remembered, None);
    }

    /// Started in the home, or a folder whose `.claude` is a Claude Code
    /// account's, the project's `.claude/skills` are the person's own:
    /// nothing is set up there, and the start says why.
    #[test]
    fn nothing_is_set_up_in_the_persons_own_skills() {
        let s = setup("personal");
        let answers = s.root.join("answers.json");
        // The project stands in for the home, then for a folder holding an
        // account (CLAUDE_CONFIG_DIR=<project>/.claude).
        for personal in [s.project.clone(), s.project.join(".claude")] {
            let personal = [personal];
            let decide = |given| decide_in(&s.catalog(), "squad", &s.project, given, &answers, &personal, &none);
            let q = question_in(&s.catalog(), "squad", &s.project, &answers, &personal, &none).expect("asked, to say why");
            let problem = q.problem.unwrap();
            assert!(problem.contains("holds your own skills") && problem.contains("start the team in a project"), "{problem}");
            assert!(decide(Some(Answer::Add)).unwrap_err().contains("holds your own skills"));
            decide(Some(Answer::Skip)).unwrap();
            assert!(!s.project.join(".claude").exists(), "nothing written");
            assert!(apply_in(&s.catalog(), "squad", &s.project, &["pdf".into()], &personal).is_err());
        }
        // A folder inside it is its own project.
        let inner = s.project.join("src");
        let personal = [s.project.clone()];
        std::fs::remove_dir_all(s.project.join(".git")).unwrap();
        let start = skills_for_start_in(&s.catalog(), "squad", &inner, &answers, &personal).unwrap();
        assert_eq!(start.plan.project, inner);
    }
}
