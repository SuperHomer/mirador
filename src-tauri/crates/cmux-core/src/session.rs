//! Session persistence: layout, per-pane cwd/command, and scrollback
//! survive restarts. Processes are not reattached — shells respawn in
//! their saved cwd, command panes restore idle (keypress reruns).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use cmux_protocol::{
    BoardPoint, BoardRect, Camera, Node, SavedScrollback, SavedSize, TaskLayout, View, WallMode, WallView,
};
use serde::{Deserialize, Serialize};

use crate::state::{PaneMeta, Tab, Workspace};

const VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionTab {
    pub id: String,
    /// Explicit user rename only (derived titles are recomputed).
    pub title: Option<String>,
    /// Absent from sessions saved before tabs had colors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub root: Node,
    pub focused: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<cmux_protocol::TeamRun>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wall: bool,
    #[serde(default, skip_serializing_if = "WallView::is_agents")]
    pub wall_view: WallView,
    #[serde(default, skip_serializing_if = "WallMode::is_focus")]
    pub wall_mode: WallMode,
    #[serde(default, skip_serializing_if = "TaskLayout::is_columns")]
    pub task_layout: TaskLayout,
    /// Absent from sessions saved before the board: the tab gets a frame
    /// and cards from its splits when it is restored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<BoardPoint>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub cards: HashMap<String, BoardRect>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionPane {
    pub cwd: Option<String>,
    /// `cwd` is what the shell reported with OSC 7 (`PaneMeta`'s latch). A
    /// shell whose holder survived the quit is the same process, which on
    /// Windows the OS still places where it was launched: without the
    /// latch the poller would take that over its own report, which an
    /// agent busy in it never prints again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cwd_from_shell: bool,
    pub command: Option<String>,
    #[serde(default)]
    pub browser_url: Option<String>,
    #[serde(default)]
    pub agent_session: Option<String>,
    /// The `CLAUDE_CONFIG_DIR` that session ran under: its resume sets it
    /// again, or Claude Code looks for the conversation in `~/.claude`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_config_dir: Option<String>,
    /// Whether that Claude Code session's exit gets reported, as
    /// `PaneMeta::agent_ends_reported`. Absent from a file saved before:
    /// such a session may have exited unseen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_ends_reported: bool,
    #[serde(default)]
    pub remote_host: Option<String>,
    /// What a remote agent's pane runs on `remote_host`: attaching to the
    /// agent's holder there. A keypress on the restored pane runs it again,
    /// back to the same agent if it is still running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_command: Option<String>,
    /// The directory a remote pane, a shell or an agent, was opened in on
    /// `remote_host`: where a restored shell starts again, and where a
    /// shell split from either starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_dir: Option<String>,
    #[serde(default)]
    pub diff_repo: Option<String>,
    #[serde(default)]
    pub diff_spec: Option<String>,
    /// Diff pane: the one file it shows, if it is limited to one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_role: Option<String>,
    /// The settings file the role's Claude Code started with: a resume
    /// passes it again, or the agent would come back without its limits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_settings: Option<String>,
    /// The prompt file the role's Claude Code started with, passed again
    /// on a resume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_prompt: Option<String>,
    /// The transcript Claude Code's hooks reported: whether it is still
    /// there says whether the session can be resumed at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_transcript: Option<std::path::PathBuf>,
    /// The wall and the task board were panes of their own before they
    /// were the two sides of a way of showing a tab. Read so that such a
    /// pane is dropped on restore rather than coming back as a shell;
    /// never written.
    #[serde(default, skip_serializing)]
    pub agent_wall: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_editor: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub settings: bool,
    /// Usage pane: it comes back empty and reads the files again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub usage: bool,
    /// GPU pane: it comes back and reads the GPUs again. It only reads, so
    /// a restored one acting at once does nothing a person would not want.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gpu: bool,
    /// Computers pane: it comes back and reads mirador.json again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub computers: bool,
    /// Shop pane: it comes back and reads mirador.json's shops again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shop: bool,
    /// Graph pane: the repository it draws, and the diff pane it
    /// retargets when a commit is clicked (ignored if that pane is gone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph_diff_pane: Option<String>,
    /// Markdown pane: the file it shows, read again on the way back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markdown_path: Option<String>,
    /// File tree pane: the directory it lists, listed again on the way back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_root: Option<String>,
    /// What's New pane: the version whose notes it shows, and the one it
    /// covers releases since, if a range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whats_new: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whats_new_since: Option<String>,
    #[serde(default, skip_serializing)]
    pub task_board: bool,
}

impl SessionPane {
    /// A pane of a type that is no more (see `agent_wall`).
    fn retired(&self) -> bool {
        self.agent_wall || self.task_board
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionFile {
    pub version: u32,
    pub tabs: Vec<SessionTab>,
    pub active_tab: String,
    pub panes: HashMap<String, SessionPane>,
    #[serde(default)]
    pub view: View,
    #[serde(default)]
    pub camera: Camera,
}

pub fn data_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
            .join("Library/Application Support/Mirador")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
                    .join(".local/share")
            })
            .join("mirador")
    }
    #[cfg(windows)]
    {
        PathBuf::from(std::env::var("APPDATA").unwrap_or_else(|_| ".".into())).join("mirador")
    }
}

pub fn session_path() -> PathBuf {
    data_dir().join("session.json")
}

pub fn scrollback_dir() -> PathBuf {
    data_dir().join("scrollback")
}

pub fn scrollback_path(pane_id: &str) -> PathBuf {
    // Pane ids are uuids we generate; still, never trust them as paths.
    let safe: String = pane_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    scrollback_dir().join(format!("{safe}.scrollback"))
}

/// Crash-safe write: temp file + rename.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

pub fn capture(workspace: &Workspace, meta: &HashMap<String, PaneMeta>) -> SessionFile {
    let tabs: Vec<SessionTab> = workspace
        .tabs
        .iter()
        .map(|t| SessionTab {
            id: t.id.clone(),
            title: t.title.clone(),
            color: t.color.clone(),
            root: t.root.clone(),
            focused: t.focused.clone(),
            team: t.team.clone(),
            wall: t.wall,
            wall_view: t.wall_view,
            wall_mode: t.wall_mode,
            task_layout: t.task_layout,
            frame: Some(t.frame),
            cards: t.cards.clone(),
        })
        .collect();
    let pane_ids: Vec<String> = workspace.all_pane_ids();
    SessionFile {
        version: VERSION,
        view: workspace.view,
        camera: workspace.camera,
        active_tab: workspace.tabs[workspace.active].id.clone(),
        panes: pane_ids
            .into_iter()
            .map(|id| {
                let m = meta.get(&id);
                (
                    id,
                    SessionPane {
                        cwd: m.and_then(|m| m.cwd.clone()),
                        cwd_from_shell: m.is_some_and(|m| m.cwd_from_shell),
                        command: m.and_then(|m| m.command.clone()),
                        browser_url: m.and_then(|m| m.browser_url.clone()),
                        agent_session: m.and_then(|m| m.agent_session.clone()),
                        agent_config_dir: m.and_then(|m| m.agent_config_dir.clone()),
                        agent_ends_reported: m.is_some_and(|m| m.agent_ends_reported),
                        remote_host: m.and_then(|m| m.remote_host.clone()),
                        remote_command: m.and_then(|m| m.remote_command.clone()),
                        remote_dir: m.and_then(|m| m.remote_dir.clone()),
                        diff_repo: m.and_then(|m| m.diff_repo.clone()),
                        diff_spec: m.and_then(|m| m.diff_spec.clone()),
                        diff_path: m.and_then(|m| m.diff_path.clone()),
                        agent_role: m.and_then(|m| m.agent_role.clone()),
                        agent_settings: m.and_then(|m| m.agent_settings.clone()),
                        agent_prompt: m.and_then(|m| m.agent_prompt.clone()),
                        agent_transcript: m.and_then(|m| m.agent_transcript.clone()),
                        agent_wall: false,
                        agent_editor: m.is_some_and(|m| m.agent_editor),
                        settings: m.is_some_and(|m| m.settings),
                        usage: m.is_some_and(|m| m.usage),
                        gpu: m.is_some_and(|m| m.gpu),
                        computers: m.is_some_and(|m| m.computers),
                        shop: m.is_some_and(|m| m.shop),
                        graph_repo: m.and_then(|m| m.graph_repo.clone()),
                        graph_diff_pane: m.and_then(|m| m.graph_diff_pane.clone()),
                        markdown_path: m.and_then(|m| m.markdown_path.clone()),
                        tree_root: m.and_then(|m| m.tree_root.clone()),
                        whats_new: m.and_then(|m| m.whats_new.clone()),
                        whats_new_since: m.and_then(|m| m.whats_new_since.clone()),
                        task_board: false,
                    },
                )
            })
            .collect(),
        tabs,
    }
}

pub fn save(file: &SessionFile) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(file)?;
    atomic_write(&session_path(), &json)
}

pub fn load() -> Option<SessionFile> {
    let text = std::fs::read_to_string(session_path()).ok()?;
    let file: SessionFile = serde_json::from_str(&text).ok()?;
    if file.version != VERSION || file.tabs.is_empty() {
        return None;
    }
    Some(file)
}

/// Rebuilds workspace + meta from a session. Invalid entries are dropped;
/// an unusable session yields None (caller starts fresh).
pub fn restore(file: SessionFile) -> Option<(Workspace, HashMap<String, PaneMeta>)> {
    let retired: Vec<&String> = file
        .panes
        .iter()
        .filter(|(_, p)| p.retired())
        .map(|(id, _)| id)
        .collect();
    let mut tabs = Vec::new();
    let mut unplaced = Vec::new();
    for mut t in file.tabs {
        let emptied = retired.iter().any(|p| {
            matches!(crate::layout::remove(&mut t.root, p), crate::layout::RemoveOutcome::BecameEmpty)
        });
        let panes = crate::layout::pane_ids(&t.root);
        if emptied || panes.is_empty() {
            continue;
        }
        let focused = if panes.contains(&t.focused) {
            t.focused
        } else {
            panes[0].clone()
        };
        let mut cards = t.cards;
        crate::board::settle(&t.root, &mut cards);
        if t.frame.is_none() {
            unplaced.push(t.id.clone());
        }
        tabs.push(Tab {
            id: t.id,
            title: t.title,
            color: t.color,
            root: t.root,
            focused,
            zoomed: None,
            team: t.team,
            wall: t.wall,
            wall_view: t.wall_view,
            wall_mode: t.wall_mode,
            task_layout: t.task_layout,
            frame: t.frame.unwrap_or_default(),
            cards,
        });
    }
    if tabs.is_empty() {
        return None;
    }
    let active = tabs
        .iter()
        .position(|t| t.id == file.active_tab)
        .unwrap_or(0);
    // Frames the session did not place go in a row, in tab order, right
    // of every frame it did.
    let mut placed: Vec<BoardRect> = tabs
        .iter()
        .filter(|t| !unplaced.contains(&t.id))
        .map(Tab::frame_rect)
        .collect();
    for tab in tabs.iter_mut().filter(|t| unplaced.contains(&t.id)) {
        tab.frame = crate::board::next_frame_origin(placed.iter().copied());
        placed.push(tab.frame_rect());
    }
    let mut workspace = Workspace {
        tabs,
        active,
        view: file.view,
        camera: file.camera,
        viewport: None,
        camera_sets: 0,
    };
    // A session written before frames were kept apart may have them
    // overlapping; from here on they never do.
    let ids: Vec<String> = workspace.tabs.iter().map(|t| t.id.clone()).collect();
    for id in ids {
        workspace.push_frames_clear(&id);
    }

    let meta = file
        .panes
        .into_iter()
        .filter(|(_, p)| !p.retired())
        .map(|(id, p)| {
            (
                id,
                PaneMeta {
                    cwd: p.cwd,
                    cwd_from_shell: p.cwd_from_shell,
                    command: p.command,
                    browser_url: p.browser_url,
                    agent_session: p.agent_session,
                    agent_config_dir: p.agent_config_dir,
                    agent_ends_reported: p.agent_ends_reported,
                    remote_host: p.remote_host,
                    remote_command: p.remote_command,
                    remote_dir: p.remote_dir,
                    diff_repo: p.diff_repo,
                    diff_spec: p.diff_spec,
                    diff_path: p.diff_path,
                    agent_role: p.agent_role,
                    agent_settings: p.agent_settings,
                    agent_prompt: p.agent_prompt,
                    agent_transcript: p.agent_transcript,
                    agent_editor: p.agent_editor,
                    settings: p.settings,
                    usage: p.usage,
                    gpu: p.gpu,
                    computers: p.computers,
                    shop: p.shop,
                    shop_idle: p.shop,
                    graph_repo: p.graph_repo,
                    graph_diff_pane: p.graph_diff_pane,
                    markdown_path: p.markdown_path,
                    tree_root: p.tree_root,
                    whats_new: p.whats_new,
                    whats_new_since: p.whats_new_since,
                    ..Default::default()
                },
            )
        })
        .collect();
    Some((workspace, meta))
}

pub fn save_scrollback(pane_id: &str, data: &str) -> std::io::Result<()> {
    atomic_write(&scrollback_path(pane_id), data.as_bytes())
}

pub fn load_scrollback(pane_id: &str) -> Option<SavedScrollback> {
    std::fs::read_to_string(scrollback_path(pane_id)).ok().map(|saved| read_scrollback(&saved))
}

/// What goes ahead of a save: the size it was taken at, as
/// `COLSxROWS` then BEL. An OSC no terminal acts on, so a version that does
/// not know it writes it into xterm harmlessly. The page writes it
/// (`scrollbackRecord` in `src/terminal/registry.ts`).
const SIZE_RECORD: &str = "\x1b]5379;mirador-size=";

/// The widest and tallest saved size replayed at it. The frontend draws no
/// line of its own wider either (`WRITE_COLS_MAX` in `TerminalPane.tsx`).
/// The page resizes its terminal to the size a save names, and an edited
/// or corrupt file naming 9999x9999 would have it allocate a hundred
/// million cells.
const SAVED_COLS_MAX: u16 = 500;
const SAVED_ROWS_MAX: u16 = 500;

/// A save split into what the terminal is fed and the size it says it was
/// taken at. With no record, or a record never ended, all of it is data; a
/// record naming no size a pane could have had is dropped, and the data
/// after it replayed at the pane's own size.
pub fn read_scrollback(saved: &str) -> SavedScrollback {
    let Some((record, data)) = saved.strip_prefix(SIZE_RECORD).and_then(|rest| rest.split_once('\x07')) else {
        return SavedScrollback { data: saved.to_string(), size: None };
    };
    // Digits only: `parse` would also take a sign.
    let number = |s: &str| {
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse::<u16>().ok()
    };
    let size = record
        .split_once('x')
        .and_then(|(cols, rows)| Some(SavedSize { cols: number(cols)?, rows: number(rows)? }))
        .filter(|s| (2..=SAVED_COLS_MAX).contains(&s.cols) && (1..=SAVED_ROWS_MAX).contains(&s.rows));
    SavedScrollback { data: data.to_string(), size }
}

pub fn delete_scrollback(pane_id: &str) {
    let _ = std::fs::remove_file(scrollback_path(pane_id));
}

/// Drops scrollback files for panes no longer in the session.
pub fn gc_scrollback(live_panes: &[String]) {
    let Ok(entries) = std::fs::read_dir(scrollback_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(pane) = name.strip_suffix(".scrollback") else {
            continue;
        };
        if !live_panes.iter().any(|p| p == pane) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cmux_protocol::SplitDir;

    #[test]
    fn a_save_with_no_record_is_all_data() {
        let back = read_scrollback("$ ls\r\n");
        assert_eq!(back, SavedScrollback { data: "$ ls\r\n".into(), size: None });
    }

    #[test]
    fn a_save_gives_the_size_it_was_taken_at() {
        let back = read_scrollback("\x1b]5379;mirador-size=120x40\x07$ ls");
        assert_eq!(back, SavedScrollback { data: "$ ls".into(), size: Some(SavedSize { cols: 120, rows: 40 }) });
        let edge = read_scrollback("\x1b]5379;mirador-size=500x500\x07x");
        assert_eq!(edge.size, Some(SavedSize { cols: 500, rows: 500 }));
    }

    #[test]
    fn a_size_no_pane_could_have_is_no_size_but_still_taken_off() {
        let records = [
            "501x40", "120x501", "9999x9999", "99999999x40", "1x40", "120x0", "0x0", "x40", "120x", "120x40x2", "+12x40",
            "big", "",
        ];
        for record in records {
            let back = read_scrollback(&format!("\x1b]5379;mirador-size={record}\x07$ ls"));
            assert_eq!(back, SavedScrollback { data: "$ ls".into(), size: None }, "{record:?}");
        }
    }

    #[test]
    fn a_record_never_ended_is_all_data() {
        let saved = "\x1b]5379;mirador-size=120x40$ ls";
        assert_eq!(read_scrollback(saved), SavedScrollback { data: saved.into(), size: None });
    }

    #[test]
    fn a_team_comes_back_with_its_tab() {
        let mut ws = Workspace::default();
        let panes = Workspace::fresh_pane_ids(2);
        let run = cmux_protocol::TeamRun {
            name: "squad".into(),
            members: vec![
                cmux_protocol::TeamSeat { name: "lead".into(), role: "planner".into(), pane: panes[0].clone(), lead: true },
                cmux_protocol::TeamSeat { name: "dev".into(), role: "dev".into(), pane: panes[1].clone(), lead: false },
            ],
            remote: None,
        };
        let tab = ws.new_team_tab(crate::teams::layout(&panes, None), run.clone(), "squad");
        let file = capture(&ws, &HashMap::new());
        let json = serde_json::to_string(&file).unwrap();
        let (back, _) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        let t = back.tabs.iter().find(|t| t.id == tab).unwrap();
        assert_eq!(t.team.as_ref(), Some(&run));
        assert_eq!(t.title.as_deref(), Some("squad"));
        // A tab with no team writes nothing for it.
        assert!(!json.contains(r#""team":null"#));
    }

    /// A team on a remote comes back knowing where it runs, and one saved
    /// before teams kept that loads as a local team.
    #[test]
    fn a_team_comes_back_knowing_where_it_runs() {
        let mut ws = Workspace::default();
        let panes = Workspace::fresh_pane_ids(1);
        let run = cmux_protocol::TeamRun {
            name: "squad".into(),
            members: vec![cmux_protocol::TeamSeat { name: "lead".into(), role: "planner".into(), pane: panes[0].clone(), lead: true }],
            remote: Some(cmux_protocol::TeamRemote { host: "box".into(), dir: "~/work".into() }),
        };
        let tab = ws.new_team_tab(crate::teams::layout(&panes, None), run.clone(), "squad");
        let json = serde_json::to_string(&capture(&ws, &HashMap::new())).unwrap();
        let (back, _) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(back.tabs.iter().find(|t| t.id == tab).unwrap().team.as_ref(), Some(&run));

        let old: cmux_protocol::TeamRun = serde_json::from_str(r#"{ "name": "squad", "members": [] }"#).unwrap();
        assert_eq!(old.remote, None);
    }

    #[test]
    fn a_wall_comes_back_with_its_tab() {
        let mut ws = Workspace::default();
        let walled = ws.focused_pane();
        let (_, plain) = ws.new_tab();
        ws.toggle_wall(&walled);
        let json = serde_json::to_string(&capture(&ws, &HashMap::new())).unwrap();
        let (back, _) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        assert!(back.tab_of_pane(&walled).unwrap().wall);
        assert!(!back.tab_of_pane(&plain).unwrap().wall);
        // Only the wall's tab writes the key.
        assert_eq!(json.matches(r#""wall":"#).count(), 1);
    }

    #[test]
    fn a_wall_comes_back_on_its_side() {
        let mut ws = Workspace::default();
        let tasks = ws.focused_pane();
        let (_, plain) = ws.new_tab();
        // On the Tasks side, then off: the side is still the tab's.
        ws.show_wall(&tasks, WallView::Tasks);
        ws.toggle_wall(&tasks);
        let json = serde_json::to_string(&capture(&ws, &HashMap::new())).unwrap();
        let (back, _) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        let tab = back.tab_of_pane(&tasks).unwrap();
        assert!(!tab.wall);
        assert_eq!(tab.wall_view, WallView::Tasks);
        assert_eq!(back.tab_of_pane(&plain).unwrap().wall_view, WallView::Agents);
        // The Agents side, the default, is not written.
        assert_eq!(json.matches(r#""wall_view":"#).count(), 1);
    }

    #[test]
    fn a_walls_layouts_come_back_with_its_tab() {
        let mut ws = Workspace::default();
        let laid_out = ws.focused_pane();
        let (_, plain) = ws.new_tab();
        ws.set_wall_mode(&laid_out, WallMode::Grid);
        ws.set_task_layout(&laid_out, TaskLayout::Swimlanes);
        let json = serde_json::to_string(&capture(&ws, &HashMap::new())).unwrap();
        let (back, _) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        let tab = back.tab_of_pane(&laid_out).unwrap();
        assert_eq!(tab.wall_mode, WallMode::Grid);
        assert_eq!(tab.task_layout, TaskLayout::Swimlanes);
        let tab = back.tab_of_pane(&plain).unwrap();
        assert_eq!(tab.wall_mode, WallMode::Focus);
        assert_eq!(tab.task_layout, TaskLayout::Columns);
        // The defaults are not written.
        assert_eq!(json.matches(r#""wall_mode":"#).count(), 1);
        assert_eq!(json.matches(r#""task_layout":"#).count(), 1);

        // A session saved before the layouts existed gets the defaults.
        let mut old: serde_json::Value = serde_json::from_str(&json).unwrap();
        for tab in old["tabs"].as_array_mut().unwrap() {
            let tab = tab.as_object_mut().unwrap();
            tab.remove("wall_mode");
            tab.remove("task_layout");
        }
        let (back, _) = restore(serde_json::from_value(old).unwrap()).unwrap();
        let tab = back.tab_of_pane(&laid_out).unwrap();
        assert_eq!(tab.wall_mode, WallMode::Focus);
        assert_eq!(tab.task_layout, TaskLayout::Columns);
    }

    #[test]
    fn a_pane_saved_before_transcripts_were_kept_loads_without_one() {
        let pane: SessionPane = serde_json::from_str(r#"{"cwd":"/w","command":null,"agent_session":"claude-fg:s1"}"#).unwrap();
        assert_eq!((pane.agent_session.as_deref(), pane.agent_transcript), (Some("claude-fg:s1"), None));
    }

    #[test]
    fn capture_restore_roundtrip() {
        let mut ws = Workspace::default();
        let a = ws.focused_pane();
        let b = ws.split_pane(&a, SplitDir::Row).unwrap();
        ws.rename_tab(&ws.tabs[0].id.clone(), "my tab");
        ws.set_tab_color(&ws.tabs[0].id.clone(), Some("purple"));
        let (_tab2, c) = ws.new_tab();
        let d = ws.split_pane(&c, SplitDir::Row).unwrap();

        let mut meta = HashMap::new();
        meta.insert(
            d.clone(),
            PaneMeta {
                agent_session: Some("codex:019a3f2e-7b1c-7d20-9e4f-0123456789ab".into()),
                agent_role: Some("coder".into()),
                agent_prompt: Some("/data/prompts/coder-1.toml".into()),
                agent_harness: Some(cmux_protocol::Harness::Codex),
                ..Default::default()
            },
        );
        meta.insert(
            a.clone(),
            PaneMeta {
                cwd: Some("/tmp".into()),
                ..Default::default()
            },
        );
        meta.insert(
            c.clone(),
            PaneMeta {
                command: Some("npm test".into()),
                ..Default::default()
            },
        );
        meta.insert(
            b.clone(),
            PaneMeta {
                agent_session: Some("claude-fg:s1".into()),
                agent_role: Some("reviewer".into()),
                agent_settings: Some("/data/prompts/reviewer-1.settings.json".into()),
                agent_prompt: Some("/data/prompts/reviewer-1-0123.md".into()),
                agent_transcript: Some("/home/u/.claude/projects/-w/s1.jsonl".into()),
                agent_status: Some(cmux_protocol::AgentStatus::Working),
                ..Default::default()
            },
        );

        let file = capture(&ws, &meta);
        let json = serde_json::to_string(&file).unwrap();
        let parsed: SessionFile = serde_json::from_str(&json).unwrap();
        let (restored, rmeta) = restore(parsed).unwrap();

        assert_eq!(restored.tabs.len(), 2);
        assert_eq!(restored.tabs[0].title.as_deref(), Some("my tab"));
        assert_eq!(restored.tabs[0].color.as_deref(), Some("purple"));
        assert_eq!(restored.tabs[1].color, None);
        assert_eq!(restored.active, 1);
        assert!(crate::layout::contains(&restored.tabs[0].root, &a));
        assert!(crate::layout::contains(&restored.tabs[0].root, &b));
        assert_eq!(rmeta[&a].cwd.as_deref(), Some("/tmp"));
        // The role survives so a resume gets its model; the status is only
        // ever what this run heard.
        assert_eq!(rmeta[&b].agent_role.as_deref(), Some("reviewer"));
        assert_eq!(rmeta[&b].agent_settings.as_deref(), Some("/data/prompts/reviewer-1.settings.json"));
        assert_eq!(rmeta[&b].agent_prompt.as_deref(), Some("/data/prompts/reviewer-1-0123.md"));
        assert_eq!(rmeta[&b].agent_transcript.as_deref(), Some(std::path::Path::new("/home/u/.claude/projects/-w/s1.jsonl")));
        assert_eq!(rmeta[&b].agent_status, None);
        assert_eq!(rmeta[&c].command.as_deref(), Some("npm test"));
        // A Codex's thread too, and it still says Codex before the poller
        // sees one.
        assert_eq!(rmeta[&d].agent_session.as_deref(), Some("codex:019a3f2e-7b1c-7d20-9e4f-0123456789ab"));
        assert_eq!(rmeta[&d].agent_role.as_deref(), Some("coder"));
        assert_eq!(rmeta[&d].agent_prompt.as_deref(), Some("/data/prompts/coder-1.toml"));
        assert_eq!(rmeta[&d].harness(), Some(cmux_protocol::Harness::Codex));
    }

    #[test]
    fn a_remote_shell_comes_back_in_its_directory() {
        let ws = Workspace::default();
        let pane = ws.focused_pane();
        let mut meta = HashMap::new();
        meta.insert(
            pane.clone(),
            PaneMeta { remote_host: Some("devbox".into()), remote_dir: Some("~/work".into()), ..Default::default() },
        );
        let json = serde_json::to_string(&capture(&ws, &meta)).unwrap();
        let (_, back) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!((back[&pane].remote_host.as_deref(), back[&pane].remote_dir.as_deref()), (Some("devbox"), Some("~/work")));
        assert_eq!(back[&pane].remote_command, None, "a shell, not an agent");
    }

    /// The directory a shell reported itself stays its own through a save:
    /// restored, what the OS says (on Windows, where PowerShell was
    /// launched) does not replace it. A file from before loads unlatched.
    #[test]
    fn the_directory_a_shell_reported_stays_latched_through_a_save() {
        let ws = Workspace::default();
        let pane = ws.focused_pane();
        let dir = std::env::temp_dir().join("proj").to_string_lossy().into_owned();
        let mut shell = PaneMeta::default();
        shell.observe_shell_cwd(dir.clone());
        let json = serde_json::to_string(&capture(&ws, &HashMap::from([(pane.clone(), shell)]))).unwrap();
        let (_, mut back) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        let m = back.get_mut(&pane).unwrap();
        assert!(m.cwd_from_shell);
        assert!(!m.observe_cwd(Some(r"C:\WINDOWS".into()), true, None));
        assert_eq!(m.cwd.as_deref(), Some(dir.as_str()));

        let mut old: serde_json::Value = serde_json::from_str(&json).unwrap();
        old["panes"][&pane].as_object_mut().unwrap().remove("cwd_from_shell").unwrap();
        let (_, back) = restore(serde_json::from_value(old).unwrap()).unwrap();
        assert!(!back[&pane].cwd_from_shell);
        assert_eq!(back[&pane].cwd.as_deref(), Some(dir.as_str()));

        // A fresh shell in its place clears it, and the next save says so:
        // not latched, not written.
        let (_, mut back) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        assert!(back.get_mut(&pane).unwrap().fresh_shell());
        let json = serde_json::to_string(&capture(&ws, &back)).unwrap();
        assert!(!json.contains("cwd_from_shell"), "{json}");
        let (_, back) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        assert!(!back[&pane].cwd_from_shell);
        assert_eq!(back[&pane].cwd.as_deref(), Some(dir.as_str()));
    }

    /// The agent's claim on its directory is not saved: across a restart
    /// nothing may be left to release it — Claude can exit while the app
    /// is down — and its resume reports it again. A shell's own latch
    /// (OSC 7) is saved, through an agent too.
    #[test]
    fn only_the_shells_latch_on_its_directory_is_saved_not_the_agents() {
        let ws = Workspace::default();
        let pane = ws.focused_pane();
        let proj = std::env::temp_dir().join("proj").to_string_lossy().into_owned();
        let work = std::env::temp_dir().join("work").to_string_lossy().into_owned();
        let home = std::env::temp_dir().join("home").to_string_lossy().into_owned();
        let saved = |m: PaneMeta| {
            let json = serde_json::to_string(&capture(&ws, &HashMap::from([(pane.clone(), m)]))).unwrap();
            restore(serde_json::from_str(&json).unwrap()).unwrap().1.remove(&pane).unwrap()
        };

        let mut agent = PaneMeta::default();
        agent.observe_agent_cwd(&work);
        let mut back = saved(agent);
        assert_eq!(back.cwd.as_deref(), Some(work.as_str()));
        assert!(back.observe_cwd(Some(home.clone()), true, None), "followed again");
        assert_eq!(back.cwd.as_deref(), Some(home.as_str()));

        let mut both = PaneMeta::default();
        both.observe_shell_cwd(proj);
        both.observe_agent_cwd(&work);
        let mut back = saved(both);
        assert_eq!((back.cwd_from_shell, back.cwd_from_agent), (true, false));
        assert!(!back.observe_cwd(Some(r"C:\WINDOWS".into()), true, None));
        assert_eq!(back.cwd.as_deref(), Some(work.as_str()));
    }

    #[test]
    fn a_claude_session_comes_back_with_its_config_directory() {
        let ws = Workspace::default();
        let pane = ws.focused_pane();
        let dir = std::env::temp_dir().join(".claude-miro").to_string_lossy().into_owned();
        let mut meta = HashMap::new();
        meta.insert(
            pane.clone(),
            PaneMeta { agent_session: Some("claude-fg:s1".into()), agent_config_dir: Some(dir.clone()), ..Default::default() },
        );
        let json = serde_json::to_string(&capture(&ws, &meta)).unwrap();
        let (_, back) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(back[&pane].agent_config_dir.as_deref(), Some(dir.as_str()));

        // Saved before there was one: the session, in the default directory.
        let mut old: serde_json::Value = serde_json::from_str(&json).unwrap();
        old["panes"][&pane].as_object_mut().unwrap().remove("agent_config_dir").unwrap();
        let (_, back) = restore(serde_json::from_value(old).unwrap()).unwrap();
        assert_eq!(back[&pane].agent_session.as_deref(), Some("claude-fg:s1"));
        assert_eq!(back[&pane].agent_config_dir, None);
    }

    /// The upgrade: a Claude Code pane saved before its exit was reported —
    /// as main wrote it, with no mark — may have exited long ago unseen, so
    /// where no process table shows an exit it comes back idle. Once a
    /// `SessionStart` has marked its session, it comes back typed in.
    #[test]
    fn a_claude_session_saved_before_its_exit_was_reported_waits_where_exits_are_unseen() {
        let saved = r#"{"version":1,"tabs":[{"id":"t1","title":null,"root":{"type":"leaf","paneId":"p1"},"focused":"p1"}],
            "active_tab":"t1","panes":{"p1":{"cwd":"/w","command":null,"browser_url":null,"agent_session":"claude-fg:a1",
            "remote_host":null,"diff_repo":null,"diff_spec":null}},"view":"tabs","camera":{"x":0.0,"y":0.0,"zoom":1.0}}"#;
        let restored = |file: SessionFile| {
            let (_, meta) = restore(file).unwrap();
            let m = &meta["p1"];
            let flags = crate::agents::ResumeFlags::default();
            crate::agents::restore_pane(m.command.as_deref(), false, m.agent_session.as_deref(), flags, None, m.agent_ends_reported, false)
        };
        let (ws, mut meta) = restore(serde_json::from_str(saved).unwrap()).unwrap();
        assert_eq!(
            restored(serde_json::from_str(saved).unwrap()),
            crate::agents::Restored { command: Some("claude --resume a1".into()), startup_input: None }
        );

        meta.get_mut("p1").unwrap().take_claude_session("claude-fg:a1".into(), true);
        let json = serde_json::to_string(&capture(&ws, &meta)).unwrap();
        assert_eq!(
            restored(serde_json::from_str(&json).unwrap()),
            crate::agents::Restored { command: None, startup_input: Some("claude --resume a1".into()) }
        );
    }

    #[test]
    fn the_board_comes_back_as_it_was_left() {
        let mut ws = Workspace::default();
        let a = ws.focused_pane();
        let (tab2, c) = ws.new_tab();
        ws.set_view(View::Board);
        ws.camera = Camera { x: 120.0, y: -60.0, zoom: 0.75 };
        let card = BoardRect { x: 50.0, y: 90.0, w: 640.0, h: 400.0 };
        ws.set_card_rect(&c, card);
        ws.set_frame_position(&tab2, BoardPoint { x: 3000.0, y: 500.0 });
        let json = serde_json::to_string(&capture(&ws, &HashMap::new())).unwrap();
        let (back, _) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(back.view, View::Board);
        assert_eq!(back.camera, ws.camera);
        assert_eq!(back.tabs[1].frame, BoardPoint { x: 3000.0, y: 500.0 });
        assert_eq!(back.tabs[1].cards[&c], card);
        assert_eq!(back.tabs[0].cards[&a], ws.tabs[0].cards[&a]);
    }

    #[test]
    fn cards_saved_overlapping_come_back_apart() {
        let mut ws = Workspace::default();
        let a = ws.focused_pane();
        let b = ws.split_pane(&a, SplitDir::Row).unwrap();
        let mut file = capture(&ws, &HashMap::new());
        // `b` saved on top of `a`, as an older or hand-edited file can.
        let first = file.tabs[0].cards[&a];
        file.tabs[0].cards.insert(b.clone(), BoardRect { x: first.x + 50.0, y: first.y + 50.0, ..first });
        let (back, _) = restore(file).unwrap();
        let cards = &back.tabs[0].cards;
        assert_eq!(cards[&a], first, "the first card where it was");
        let (x, y) = (cards[&a], cards[&b]);
        assert!(x.x + x.w <= y.x || y.x + y.w <= x.x || x.y + x.h <= y.y || y.y + y.h <= x.y, "{x:?} {y:?}");
    }

    #[test]
    fn frames_saved_overlapping_come_back_apart() {
        let mut ws = Workspace::default();
        ws.new_tab();
        let mut file = capture(&ws, &HashMap::new());
        file.tabs[1].frame = Some(BoardPoint { x: 50.0, y: 50.0 });
        let (back, _) = restore(file).unwrap();
        let (a, b) = (back.tabs[0].frame_rect(), back.tabs[1].frame_rect());
        assert!(b.x >= a.x + a.w, "{a:?} {b:?}");
    }

    #[test]
    fn a_session_saved_before_the_board_gets_one() {
        // What a release before the board wrote: no view, camera, frames
        // or cards.
        let json = r#"{
            "version": 1,
            "tabs": [
                {"id": "t1", "title": null, "focused": "a",
                 "root": {"type": "split", "dir": "row", "ratios": [0.5, 0.5],
                          "children": [{"type": "leaf", "paneId": "a"}, {"type": "leaf", "paneId": "b"}]}},
                {"id": "t2", "title": "two", "focused": "c",
                 "root": {"type": "leaf", "paneId": "c"}}
            ],
            "active_tab": "t2",
            "panes": {"a": {"cwd": "/tmp"}, "b": {}, "c": {}}
        }"#;
        let (ws, _) = restore(serde_json::from_str(json).unwrap()).unwrap();
        assert_eq!(ws.view, View::Tabs);
        assert_eq!(ws.camera, Camera::default());
        // Its splits as cards, its frames in a row in tab order.
        assert_eq!(ws.tabs[0].cards, crate::board::default_cards(&ws.tabs[0].root));
        assert_eq!(ws.tabs[0].frame, BoardPoint::default());
        let first = ws.tabs[0].frame_rect();
        assert_eq!(ws.tabs[1].frame.x, first.x + first.w + crate::board::FRAME_GAP);
        assert!(ws.tabs[1].cards.contains_key("c"));
        // And no tab is a wall, each on the Agents side when it becomes one.
        assert!(ws.tabs.iter().all(|t| !t.wall && t.wall_view == WallView::Agents));
    }

    #[test]
    fn graph_markdown_file_tree_and_whats_new_panes_come_back_as_themselves() {
        let mut ws = Workspace::default();
        let graph = ws.focused_pane();
        let diff = ws.split_pane(&graph, SplitDir::Row).unwrap();
        let markdown = ws.split_pane(&graph, SplitDir::Column).unwrap();
        let files = ws.split_pane(&markdown, SplitDir::Row).unwrap();
        let (_tab, news) = ws.new_tab();
        let meta = HashMap::from([
            (
                graph.clone(),
                PaneMeta {
                    cwd: Some("/src/mirador".into()),
                    graph_repo: Some("/src/mirador".into()),
                    graph_diff_pane: Some(diff.clone()),
                    ..Default::default()
                },
            ),
            (
                diff.clone(),
                PaneMeta {
                    diff_repo: Some("/src/mirador".into()),
                    diff_spec: Some("0e47a2c".into()),
                    diff_path: Some("src/main.rs".into()),
                    ..Default::default()
                },
            ),
            (
                markdown.clone(),
                PaneMeta { markdown_path: Some("/src/mirador/README.md".into()), ..Default::default() },
            ),
            (
                files.clone(),
                PaneMeta { tree_root: Some("/src/mirador".into()), ..Default::default() },
            ),
            (
                news.clone(),
                PaneMeta { whats_new: Some("0.1.37".into()), whats_new_since: Some("0.1.35".into()), ..Default::default() },
            ),
        ]);

        let json = serde_json::to_string(&capture(&ws, &meta)).unwrap();
        let (_, rmeta) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(rmeta[&graph].graph_repo.as_deref(), Some("/src/mirador"));
        assert_eq!(rmeta[&graph].graph_diff_pane.as_deref(), Some(diff.as_str()));
        assert_eq!(rmeta[&markdown].markdown_path.as_deref(), Some("/src/mirador/README.md"));
        assert_eq!(rmeta[&files].tree_root.as_deref(), Some("/src/mirador"));
        assert_eq!(rmeta[&diff].diff_path.as_deref(), Some("src/main.rs"));
        assert_eq!(rmeta[&news].whats_new.as_deref(), Some("0.1.37"));
        assert_eq!(rmeta[&news].whats_new_since.as_deref(), Some("0.1.35"));
        // A plain shell's entry gains none of them.
        assert!(!json.contains("\"graph_repo\":null") && !json.contains("whats_new\":null"));
        assert!(!json.contains("markdown_path\":null") && !json.contains("tree_root\":null"));
        assert!(!json.contains("diff_path\":null"));
    }

    #[test]
    fn a_usage_pane_comes_back_as_one() {
        let mut ws = Workspace::default();
        let shell = ws.focused_pane();
        let usage = ws.split_pane(&shell, SplitDir::Row).unwrap();
        let meta = HashMap::from([(usage.clone(), PaneMeta { usage: true, ..Default::default() })]);
        let json = serde_json::to_string(&capture(&ws, &meta)).unwrap();
        let (_, rmeta) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        assert!(rmeta[&usage].usage);
        assert!(!rmeta.get(&shell).is_some_and(|m| m.usage));
        // A shell's entry does not say it is not one.
        assert_eq!(json.matches("\"usage\"").count(), 1);
    }

    #[test]
    fn a_gpu_pane_comes_back_as_one() {
        let mut ws = Workspace::default();
        let shell = ws.focused_pane();
        let gpu = ws.split_pane(&shell, SplitDir::Row).unwrap();
        let meta = HashMap::from([(gpu.clone(), PaneMeta { gpu: true, ..Default::default() })]);
        let json = serde_json::to_string(&capture(&ws, &meta)).unwrap();
        let (_, rmeta) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        assert!(rmeta[&gpu].gpu);
        assert!(!rmeta.get(&shell).is_some_and(|m| m.gpu));
        assert_eq!(json.matches("\"gpu\"").count(), 1);
    }

    #[test]
    fn a_computers_pane_comes_back_as_one() {
        let mut ws = Workspace::default();
        let shell = ws.focused_pane();
        let computers = ws.split_pane(&shell, SplitDir::Row).unwrap();
        let meta = HashMap::from([(computers.clone(), PaneMeta { computers: true, ..Default::default() })]);
        let json = serde_json::to_string(&capture(&ws, &meta)).unwrap();
        let (_, rmeta) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        assert!(rmeta[&computers].computers);
        assert!(!rmeta.get(&shell).is_some_and(|m| m.computers));
        // A shell's entry does not say it is not one.
        assert_eq!(json.matches("\"computers\"").count(), 1);
    }

    #[test]
    fn a_shop_pane_comes_back_as_one() {
        let mut ws = Workspace::default();
        let shell = ws.focused_pane();
        let shop = ws.split_pane(&shell, SplitDir::Row).unwrap();
        let meta = HashMap::from([(shop.clone(), PaneMeta { shop: true, ..Default::default() })]);
        let json = serde_json::to_string(&capture(&ws, &meta)).unwrap();
        let (_, rmeta) = restore(serde_json::from_str(&json).unwrap()).unwrap();
        assert!(rmeta[&shop].shop);
        assert!(rmeta[&shop].shop_idle, "it comes back idle: nothing fetched with no keypress");
        assert!(!rmeta.get(&shell).is_some_and(|m| m.shop));
        assert_eq!(json.matches("\"shop\"").count(), 1);
        assert!(!json.contains("shop_idle"), "idle is never saved");
    }

    #[test]
    fn a_session_saved_before_graph_and_whats_new_were_kept_still_loads() {
        let json = r#"{
            "version": 1,
            "tabs": [{"id": "t", "title": null, "focused": "a", "root": {"type": "leaf", "paneId": "a"}}],
            "active_tab": "t",
            "panes": {"a": {"cwd": "/tmp", "command": null, "diff_repo": null}}
        }"#;
        let (ws, meta) = restore(serde_json::from_str(json).unwrap()).unwrap();
        assert_eq!(ws.tabs.len(), 1);
        assert_eq!(meta["a"].cwd.as_deref(), Some("/tmp"));
        assert_eq!((meta["a"].graph_repo.as_deref(), meta["a"].whats_new.as_deref()), (None, None));
    }

    #[test]
    fn an_old_wall_or_board_pane_is_dropped_on_restore() {
        // The wall was a pane: here alone in a tab of its own, and split
        // beside a shell in another.
        let json = r#"{
            "version": 1,
            "tabs": [
                {"id": "work", "title": null, "focused": "a",
                 "root": {"type": "split", "dir": "row", "ratios": [0.5, 0.5],
                          "children": [{"type": "leaf", "paneId": "a"}, {"type": "leaf", "paneId": "b"}]}},
                {"id": "walltab", "title": null, "focused": "w",
                 "root": {"type": "leaf", "paneId": "w"}},
                {"id": "mixed", "title": null, "focused": "v",
                 "root": {"type": "split", "dir": "row", "ratios": [0.5, 0.5],
                          "children": [{"type": "leaf", "paneId": "c"}, {"type": "leaf", "paneId": "v"}]}},
                {"id": "boardtab", "title": null, "focused": "t",
                 "root": {"type": "leaf", "paneId": "t"}},
                {"id": "beside", "title": null, "focused": "d",
                 "root": {"type": "split", "dir": "row", "ratios": [0.5, 0.5],
                          "children": [{"type": "leaf", "paneId": "d"}, {"type": "leaf", "paneId": "u"}]}}
            ],
            "active_tab": "walltab",
            "panes": {"a": {"cwd": "/tmp"}, "b": {}, "c": {}, "d": {},
                      "w": {"agent_wall": true, "agent_wall_tab": "work"},
                      "v": {"agent_wall": true, "agent_wall_tab": "work"},
                      "t": {"task_board": true, "task_board_tab": "work"},
                      "u": {"task_board": true, "task_board_tab": "beside"}}
        }"#;
        let (ws, meta) = restore(serde_json::from_str(json).unwrap()).unwrap();
        let ids: Vec<&str> = ws.tabs.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["work", "mixed", "beside"], "a wall's or a board's own tab goes with it");
        // It was the active tab: the first takes its place.
        assert_eq!(ws.tabs[ws.active].id, "work");
        assert_eq!(crate::layout::pane_ids(&ws.tabs[0].root), ["a", "b"]);
        assert_eq!(crate::layout::pane_ids(&ws.tabs[1].root), ["c"]);
        assert_eq!(ws.tabs[1].focused, "c");
        assert!(!ws.tabs[1].cards.contains_key("v"));
        assert_eq!(crate::layout::pane_ids(&ws.tabs[2].root), ["d"]);
        assert!(!ws.tabs[2].cards.contains_key("u"));
        for gone in ["w", "v", "t", "u"] {
            assert!(!meta.contains_key(gone), "{gone}");
        }
        assert_eq!(meta["a"].cwd.as_deref(), Some("/tmp"));
        // And they are never written again.
        let json = serde_json::to_string(&capture(&ws, &meta)).unwrap();
        assert!(!json.contains("agent_wall") && !json.contains("task_board"));
    }

    #[test]
    fn a_session_of_only_an_old_wall_restores_nothing() {
        let json = r#"{
            "version": 1,
            "tabs": [{"id": "walltab", "title": null, "focused": "w",
                      "root": {"type": "leaf", "paneId": "w"}}],
            "active_tab": "walltab",
            "panes": {"w": {"agent_wall": true}}
        }"#;
        assert!(restore(serde_json::from_str(json).unwrap()).is_none());
    }

    #[test]
    fn restore_fixes_bad_focus_and_drops_empty() {
        let ws = Workspace::default();
        let meta = HashMap::new();
        let mut file = capture(&ws, &meta);
        file.tabs[0].focused = "nonexistent".into();
        let (restored, _) = restore(file).unwrap();
        assert!(crate::layout::contains(
            &restored.tabs[0].root,
            &restored.tabs[0].focused
        ));
    }

    #[test]
    fn wrong_version_rejected_by_load_shape() {
        let ws = Workspace::default();
        let mut file = capture(&ws, &HashMap::new());
        file.version = 99;
        let json = serde_json::to_string(&file).unwrap();
        let parsed: SessionFile = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.version, 99); // load() checks this and returns None
    }
}
