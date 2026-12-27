//! Mirador configuration: `~/.config/mirador/mirador.json` is the primary config;
//! themes can additionally be imported from Ghostty configs or wezterm
//! color-scheme TOML files. Resolution order (later wins):
//! builtin defaults → imported theme source → explicit mirador.json values.

pub mod ghostty;
pub mod settings;
pub mod zoom;
pub mod ui;
pub mod wezterm;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use cmux_protocol::{AgentClick, AgentRole, CustomCommand, Shop, MarkdownClick, OpensIn, RailPosition, ResolvedColors, ResolvedConfig, UiColors};
use serde::{Deserialize, Serialize};

/// Partial theme extracted from an import source; `None` fields fall back.
#[derive(Debug, Default, Clone)]
pub struct ImportedTheme {
    pub background: Option<String>,
    pub foreground: Option<String>,
    pub cursor: Option<String>,
    pub selection_background: Option<String>,
    pub palette: [Option<String>; 16],
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
}

/// On-disk mirador.json shape. Everything optional; defaults fill the gaps.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// "auto" (ghostty config if present), "ghostty", "wezterm", "builtin"
    /// (or "none"), or the name of one of [`NAMED_THEMES`].
    pub theme_source: Option<String>,
    /// wezterm scheme name (in ~/.config/wezterm/colors) or a .toml path.
    pub wezterm_scheme: Option<String>,
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
    /// The size of the whole window, as a browser's page zoom: 1 is the
    /// standard size, kept to [`zoom::UI_SCALE_MIN`]..=[`zoom::UI_SCALE_MAX`].
    /// The terminals' own zoom (`font_size`) applies on top of it.
    pub ui_scale: Option<f64>,
    pub scrollback: Option<u32>,
    /// macOS only: send Option+key as Meta (ESC-prefixed) instead of letting
    /// it type the character it produces. Off by default — on Swiss, German,
    /// French and other non-US layouts Option is how you type `[ ] { } | \`,
    /// and Meta mode eats them. Turn it on for readline's Alt+B / Alt+F.
    pub mac_option_is_meta: Option<bool>,
    pub colors: Option<ColorOverrides>,
    /// Program panes run. Defaults to `$SHELL` on macOS/Linux and
    /// PowerShell 7 → Windows PowerShell → cmd.exe on Windows. Point it at
    /// e.g. `C:\Program Files\Git\bin\bash.exe` for a POSIX shell.
    pub shell: Option<String>,
    /// Arguments for a custom `shell`. When set, Mirador adds none of its
    /// own (no `-l`, no PowerShell prompt hook).
    pub shell_args: Option<Vec<String>>,
    /// Where a new tab's first pane starts. Splits always inherit their
    /// source pane's directory, so this only applies to panes with nothing
    /// to inherit. Unset → the home directory, as before.
    pub default_cwd: Option<String>,
    /// Keep terminals running when Mirador quits, and reattach to them on
    /// the next launch. On unless set to `false`; read when a pane opens,
    /// so changing it applies to new panes.
    pub persist_sessions: Option<bool>,
    /// Windows only: let panes start in the Windows folder (`%SystemRoot%`)
    /// or its System32. Off unless set to `true`: a pane saved there starts
    /// in `defaultCwd` or the home folder, and the app leaves that folder
    /// when it starts.
    pub allow_system_folder: Option<bool>,
    /// Windows only: the ConPTY panes run under, "auto" (the default: the
    /// first conpty.dll Windows finds, PATH included, else the system's),
    /// "system", or the absolute path of a folder holding conpty.dll and
    /// OpenConsole.exe. See `pty::conpty`.
    pub conpty: Option<String>,
    /// How many agents a page of the wall's Grid layout holds: 4, 6 or 9.
    /// Anything else is 4.
    pub agents_per_tab: Option<u32>,
    /// What starting a team may cost, in US dollars, before its weight
    /// warns. Anything but a positive number is the default, 0.5.
    pub team_cost_warn_usd: Option<f64>,
    /// What clicking an agent in the sidebar does: "wall" (its tab's wall,
    /// in Focus on that agent) or "pane" (the agent alone, filling its
    /// tab). Anything else is "wall". A string rather than `AgentClick`, so
    /// a bad value is ignored instead of failing the whole file.
    pub agent_click: Option<String>,
    /// Where the app opens the roles, ways and teams editor ("tab", the
    /// default, or "split"), a diff and the commit graph ("split", the
    /// default, or "tab"). Strings for the same reason as `agent_click`.
    pub editor_opens_in: Option<String>,
    pub diff_opens_in: Option<String>,
    pub graph_opens_in: Option<String>,
    /// What a click on a Markdown file's path a terminal prints does:
    /// "reveal" (in Finder or Explorer, as any other file; the default) or
    /// "view" (in a Markdown pane), and where that pane opens: "split", the
    /// default, or "tab". Strings for the same reason as `agent_click`.
    pub markdown_click: Option<String>,
    pub markdown_opens_in: Option<String>,
    /// The command that opens a pane's directory in the person's editor,
    /// with arguments if it needs them ("subl -n"); the directory is put
    /// last. Unset or blank → "code", VS Code.
    pub external_editor: Option<String>,
    /// The sidebar's width in pixels, set by dragging its edge or by hand:
    /// [`SIDEBAR_WIDTH`], a value outside it brought in. Unset → 248.
    pub sidebar_width: Option<u32>,
    /// Whether the sidebar shows this computer's GPUs, under the accounts
    /// in its Usage section. Unset → shown. Hidden, they are not read.
    pub sidebar_gpu: Option<bool>,
    /// Whether each row of a file tree pane has an icon for its type.
    /// Unset → shown.
    pub file_tree_icons: Option<bool>,
    /// The width of Focus's rail, the column beside the agent shown large,
    /// in pixels: [`FOCUS_RAIL_WIDTH`], as `sidebar_width`. Unset → about
    /// a third of the wall, which a fixed width cannot say.
    pub focus_rail_width: Option<u32>,
    /// Where Focus shows the wall's other agents and tools: "right" (the
    /// rail, the default), "top" (tabs in the header of the one shown
    /// large) or "bottom" (a row of tabs under it). Anything else is
    /// "right". A string for the same reason as `agent_click`.
    pub focus_rail_position: Option<String>,
    /// The color of the messages agents send each other with `mira agent
    /// send`, in the receiving agent's pane: `#rgb` or `#rrggbb`, or
    /// "none" or `false` to leave them as the agent draws them. Anything
    /// else is [`AGENT_MESSAGE_COLOR`]. Any JSON value, so `false` is one
    /// and a bad value is ignored instead of failing the whole file.
    pub agent_message_color: Option<serde_json::Value>,
    pub keybindings: HashMap<String, String>,
    pub custom_commands: Vec<CustomCommand>,
    /// Named ways to start a Claude Code agent, each with its own model
    /// and system prompt: the palette's *New Agent* entries, `mira agent
    /// new <role>`.
    pub agent_roles: Vec<AgentRole>,
    /// Computers agents can work on over SSH, added, changed and removed
    /// from the Computers pane or `mira computer` (`settings`).
    pub computers: Vec<Computer>,
    /// Team shops added with `mira shop add`, after the official one
    /// (`shops_in`).
    pub shops: Vec<Shop>,
    /// Claude Code config directories whose account usage always shows,
    /// each with the name its row goes by (`usage`). Others show once an
    /// agent runs in them.
    pub claude_accounts: Vec<ClaudeAccount>,
}

/// A Claude Code account: the config directory it keeps its sign-in and
/// transcripts in (what `CLAUDE_CONFIG_DIR` names, `~` allowed) and a name
/// for it. Fields default, as `Computer`'s do, so a bad entry is dropped
/// by [`claude_accounts_in`] rather than failing the file.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClaudeAccount {
    pub name: String,
    pub config_dir: String,
}

/// A computer agents can work on: an ssh host — an alias from
/// ~/.ssh/config, or a destination as `ssh` takes it — and the directory
/// on it where the work is. `name` is what the palette and the `--on` of
/// `mira agent new` and `mira team start` call it. Every field defaults,
/// as `AgentRole`'s do, so a hand-edited entry missing one is dropped by
/// [`computers_in`] rather than failing the whole file, and every other
/// setting with it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Computer {
    pub name: String,
    pub host: String,
    pub dir: String,
}

/// The sidebar's width in pixels unless `sidebarWidth` sets one.
pub const SIDEBAR_WIDTH_DEFAULT: u32 = 248;

/// What `sidebarWidth` takes, in pixels. Narrower cuts the tab rows to
/// nothing, wider leaves a small window little else. The drag stays inside
/// it too (`SIDEBAR_WIDTH` in `src/layout/useDragWidth.ts`), and a write
/// outside it is refused (`settings::set_config_value`).
pub const SIDEBAR_WIDTH: std::ops::RangeInclusive<u32> = 160..=600;

/// What `focusRailWidth` takes, in pixels: down to 150, a rail of names
/// and status marks beside an agent given nearly the whole wall, and up
/// to more than a wide screen needs. Unset, the rail keeps its own 240
/// (styles.css, `.focus-layout`); set, it may go narrower. The layout
/// also leaves the agent shown large its own least width, however wide
/// the rail is set.
pub const FOCUS_RAIL_WIDTH: std::ops::RangeInclusive<u32> = 150..=1600;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ColorOverrides {
    pub background: Option<String>,
    pub foreground: Option<String>,
    pub cursor: Option<String>,
    pub selection_background: Option<String>,
    pub palette: Option<Vec<String>>,
}

pub fn config_dir() -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(std::env::var("APPDATA").unwrap_or_else(|_| ".".into())).join("mirador")
    }
    #[cfg(not(windows))]
    {
        std::env::var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
                    .join(".config")
            })
            .join("mirador")
    }
}

/// Where Mirador keeps its own sockets: the session holders' and the SSH
/// ControlMaster's. Under `$XDG_RUNTIME_DIR` when it is set, so a sandbox
/// instance with its own runtime dir can never see — let alone attach —
/// the real app's; otherwise `~/.mirador`. Not the config or the data
/// directory: a Unix socket path must fit in 104 bytes, and those can be
/// long (`~/Library/Application Support/Mirador` alone puts a holder's at
/// ~100). Not the temp directory either: it is swept of files untouched
/// for days, which would cut a long-lived session off from its socket.
#[cfg(unix)]
pub fn runtime_dir() -> PathBuf {
    runtime_dir_from(std::env::var("XDG_RUNTIME_DIR").ok(), std::env::var("HOME").ok())
}

#[cfg(unix)]
fn runtime_dir_from(xdg_runtime_dir: Option<String>, home: Option<String>) -> PathBuf {
    match xdg_runtime_dir {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir).join("mirador"),
        _ => PathBuf::from(home.unwrap_or_else(|| ".".into())).join(".mirador"),
    }
}

pub fn config_path() -> PathBuf {
    config_dir().join("mirador.json")
}

/// The user's home directory (`%USERPROFILE%` on Windows).
pub fn home_dir() -> Option<String> {
    #[cfg(windows)]
    {
        std::env::var("USERPROFILE").ok()
    }
    #[cfg(not(windows))]
    {
        std::env::var("HOME").ok()
    }
}

/// The `persistSessions` key: whether new panes run in a session holder.
pub fn persist_sessions() -> bool {
    persist_sessions_in(&load().0)
}

/// On unless the user said `false`: shipped opt-in in v0.1.18 and v0.1.19,
/// on by default since.
fn persist_sessions_in(cfg: &Config) -> bool {
    cfg.persist_sessions.unwrap_or(true)
}

/// The `allowSystemFolder` key: whether panes may start in Windows' own
/// folder. Read when a pane starts and when the app starts.
pub fn allow_system_folder() -> bool {
    allow_system_folder_in(&load().0)
}

/// Off unless the user said `true`: a process started in `%SystemRoot%`
/// loses the person's project, so running one there has to be asked for.
fn allow_system_folder_in(cfg: &Config) -> bool {
    cfg.allow_system_folder.unwrap_or(false)
}

/// Where a new tab's first pane starts, from the `defaultCwd` config key.
/// A split inherits its source pane's cwd and never consults this.
///
/// `~` and `~/…` expand against the home directory; anything else has to be
/// an absolute path, since the app's own working directory is not somewhere
/// a user can reason about. A value that is not a directory is reported and
/// ignored, leaving the home-directory fallback in `pty::shell` in place.
/// Read per tab, like the `shell` key, so an edited config applies to the
/// next one.
pub fn default_cwd() -> Option<String> {
    let (cfg, _) = load();
    let path = expand_tilde(cfg.default_cwd?.trim())?;
    if Path::new(&path).is_dir() {
        return Some(path);
    }
    eprintln!(
        "mirador: defaultCwd {path:?} is not a directory; new tabs open in the home directory"
    );
    None
}

/// Expands a leading `~` (alone or followed by a separator) against the home
/// directory. `~user` is not supported and passes through untouched.
pub(crate) fn expand_tilde(raw: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    let Some(rest) = raw.strip_prefix('~') else {
        return Some(raw.to_string());
    };
    if !(rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\')) {
        return Some(raw.to_string());
    }
    let home = home_dir()?;
    if rest.is_empty() {
        return Some(home);
    }
    Some(format!("{}{}", home.trim_end_matches(['/', '\\']), rest))
}

/// Loads mirador.json (missing file → defaults; parse errors are reported but
/// fall back to defaults so a typo can't brick the terminal).
pub fn load() -> (Config, Option<String>) {
    match std::fs::read_to_string(config_path()) {
        Ok(text) => match serde_json::from_str::<Config>(&text) {
            Ok(cfg) => (cfg, None),
            Err(e) => (Config::default(), Some(format!("mirador.json: {e}"))),
        },
        Err(_) => (Config::default(), None),
    }
}

/// Sets `agentsPerTab` in mirador.json, from the wall's own control.
pub fn set_agents_per_tab(n: u8) -> Result<(), String> {
    set_agents_per_tab_in(&config_path(), n)
}

/// Sets `agentsPerTab` to `n` (4, 6 or 9) in the file at `path`, as any
/// setting is written: only that key changes.
fn set_agents_per_tab_in(path: &Path, n: u8) -> Result<(), String> {
    settings::set_config_value_in(path, "agentsPerTab", Some(n.into()))
}

/// Writes a starter config if none exists, so users can discover options.
pub fn write_default_if_missing() {
    let path = config_path();
    if path.exists() {
        return;
    }
    let _ = std::fs::create_dir_all(config_dir());
    let starter = serde_json::json!({
        "themeSource": "auto",
        "keybindings": default_keybindings(),
        "customCommands": [],
    });
    let _ = std::fs::write(path, serde_json::to_string_pretty(&starter).unwrap());
}

/// macOS: Cmd is free, so single-modifier bindings are safe.
#[cfg(target_os = "macos")]
const DEFAULT_KEYBINDINGS: &[(&str, &str)] = &[
    ("mod+t", "new_tab"),
    ("mod+w", "close_pane"),
    ("mod+shift+w", "close_tab"),
    ("mod+d", "split_right"),
    ("mod+shift+d", "split_down"),
    ("mod+g", "new_diff_pane"),
    ("mod+shift+a", "agent_wall"),
    ("mod+alt+left", "focus_left"),
    ("mod+alt+right", "focus_right"),
    ("mod+alt+up", "focus_up"),
    ("mod+alt+down", "focus_down"),
    ("mod+alt+shift+left", "swap_left"),
    ("mod+alt+shift+right", "swap_right"),
    ("mod+alt+shift+up", "swap_up"),
    ("mod+alt+shift+down", "swap_down"),
    ("mod+b", "toggle_sidebar"),
    ("mod+k", "command_palette"),
    ("mod+i", "notifications"),
    ("mod+shift+]", "next_tab"),
    ("mod+shift+[", "prev_tab"),
    ("mod+1", "tab_1"),
    ("mod+2", "tab_2"),
    ("mod+3", "tab_3"),
    ("mod+4", "tab_4"),
    ("mod+5", "tab_5"),
    ("mod+6", "tab_6"),
    ("mod+7", "tab_7"),
    ("mod+8", "tab_8"),
    ("mod+9", "tab_9"),
    ("mod+shift+o", "toggle_board"),
    ("mod+0", "board_fit"),
    // The terminals' zoom, as every Mac app's text zoom. Cmd+0, its usual
    // reset, is the board's; the reset is in the palette.
    ("mod+=", "terminal_zoom_in"),
    ("mod+plus", "terminal_zoom_in"),
    ("mod+shift+plus", "terminal_zoom_in"),
    ("mod+minus", "terminal_zoom_out"),
    ("mod+f", "find"),
];

/// Windows/Linux: plain Ctrl belongs to the program in the pane — Ctrl+C
/// interrupts, Ctrl+D is EOF, Ctrl+W kills a word. So the app's own
/// bindings live on Ctrl+Shift, as in every other terminal on these
/// platforms, and copy/paste get the usual Ctrl+Shift+C/V (there is no app
/// menu to provide them, unlike macOS).
///
/// Ctrl+Alt is avoided for letters: it *is* AltGr on international
/// keyboards, so those combos both fail to arrive as the expected letter
/// and would steal character input from anyone typing @ or [ with it. The
/// pairs macOS spells with Shift therefore take a second letter here
/// (split down is Ctrl+Shift+E) rather than a second modifier.
///
/// Zoom is the exception, on Windows Terminal's keys: plain Ctrl with the
/// equals, plus, minus and zero keys zooms the terminals (plus being the
/// numpad's, or Shift and whichever key makes it on the layout). They type
/// nothing a shell needs.
///
/// Find is Ctrl+Shift+F, Windows Terminal's key. Plain Ctrl+F stays
/// unbound: it is readline's forward-char, and agents' TUIs use it too.
#[cfg(not(target_os = "macos"))]
const DEFAULT_KEYBINDINGS: &[(&str, &str)] = &[
    ("ctrl+shift+t", "new_tab"),
    ("ctrl+shift+w", "close_pane"),
    ("ctrl+shift+q", "close_tab"),
    ("ctrl+shift+d", "split_right"),
    ("ctrl+shift+e", "split_down"),
    ("ctrl+shift+g", "new_diff_pane"),
    ("ctrl+shift+a", "agent_wall"),
    ("ctrl+alt+left", "focus_left"),
    ("ctrl+alt+right", "focus_right"),
    ("ctrl+alt+up", "focus_up"),
    ("ctrl+alt+down", "focus_down"),
    ("ctrl+alt+shift+left", "swap_left"),
    ("ctrl+alt+shift+right", "swap_right"),
    ("ctrl+alt+shift+up", "swap_up"),
    ("ctrl+alt+shift+down", "swap_down"),
    ("ctrl+shift+b", "toggle_sidebar"),
    ("ctrl+shift+k", "command_palette"),
    ("ctrl+shift+i", "notifications"),
    ("ctrl+shift+c", "copy"),
    ("ctrl+shift+v", "paste"),
    ("ctrl+tab", "next_tab"),
    ("ctrl+shift+tab", "prev_tab"),
    ("alt+1", "tab_1"),
    ("alt+2", "tab_2"),
    ("alt+3", "tab_3"),
    ("alt+4", "tab_4"),
    ("alt+5", "tab_5"),
    ("alt+6", "tab_6"),
    ("alt+7", "tab_7"),
    ("alt+8", "tab_8"),
    ("alt+9", "tab_9"),
    ("ctrl+shift+o", "toggle_board"),
    ("ctrl+shift+0", "board_fit"),
    ("ctrl+=", "terminal_zoom_in"),
    ("ctrl+plus", "terminal_zoom_in"),
    ("ctrl+shift+plus", "terminal_zoom_in"),
    ("ctrl+minus", "terminal_zoom_out"),
    ("ctrl+0", "terminal_zoom_reset"),
    ("ctrl+shift+f", "find"),
];

pub fn default_keybindings() -> HashMap<String, String> {
    DEFAULT_KEYBINDINGS
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// A monospace stack that exists on the platform without asking the user to
/// install anything.
fn default_font_family() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Menlo, Monaco, 'Courier New', monospace"
    }
    #[cfg(target_os = "windows")]
    {
        "'Cascadia Mono', Consolas, 'Courier New', monospace"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "'DejaVu Sans Mono', 'Liberation Mono', monospace"
    }
}

/// Catppuccin Mocha — the builtin fallback theme.
fn builtin_colors() -> ResolvedColors {
    ResolvedColors {
        background: "#1e1e2e".into(),
        foreground: "#cdd6f4".into(),
        cursor: "#f5e0dc".into(),
        selection_background: "#585b70".into(),
        palette: [
            "#45475a", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5",
            "#bac2de", "#585b70", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7",
            "#94e2d5", "#a6adc8",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
        ui: ui::builtin_ui(),
    }
}

/// devaslife, a Solarized-dark variant, from a friend's iTerm2 profile.
fn devaslife() -> ImportedTheme {
    ImportedTheme {
        background: Some("#001b21".into()),
        foreground: Some("#839496".into()),
        cursor: Some("#839496".into()),
        selection_background: Some("#073642".into()),
        palette: [
            "#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198",
            "#eee8d5", "#002b36", "#cb4b16", "#586e75", "#657b83", "#839496", "#6c71c4",
            "#93a1a1", "#fdf6e3",
        ]
        .map(|c| Some(c.to_string())),
        font_family: Some(format!("Monaco, {}", default_font_family())),
        font_size: Some(12.0),
    }
}

/// Catppuccin Latte, the light flavor, as catppuccin/ghostty's
/// catppuccin-latte.conf sets a terminal.
fn catppuccin_latte() -> ImportedTheme {
    ImportedTheme {
        background: Some("#eff1f5".into()),
        foreground: Some("#4c4f69".into()),
        cursor: Some("#dc8a78".into()),
        selection_background: Some("#d8dae1".into()),
        palette: [
            "#5c5f77", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#ea76cb", "#179299",
            "#acb0be", "#6c6f85", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#ea76cb",
            "#179299", "#bcc0cc",
        ]
        .map(|c| Some(c.to_string())),
        font_family: None,
        font_size: None,
    }
}

/// Tokyo Night, the night variant, as folke/tokyonight.nvim's
/// extras/ghostty/tokyonight_night sets a terminal.
fn tokyo_night() -> ImportedTheme {
    ImportedTheme {
        background: Some("#1a1b26".into()),
        foreground: Some("#c0caf5".into()),
        cursor: Some("#c0caf5".into()),
        selection_background: Some("#283457".into()),
        palette: [
            "#15161e", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff",
            "#a9b1d6", "#414868", "#ff899d", "#9fe044", "#faba4a", "#8db0ff", "#c7a9ff",
            "#a4daff", "#c0caf5",
        ]
        .map(|c| Some(c.to_string())),
        font_family: None,
        font_size: None,
    }
}

/// Gruvbox Dark, medium contrast: the 16 ANSI as gruvbox.vim gives
/// Neovim's terminal (and gruvbox-contrib's Xresources port), the cursor
/// in the foreground and the selection in bg3, as its Visual is.
fn gruvbox_dark() -> ImportedTheme {
    ImportedTheme {
        background: Some("#282828".into()),
        foreground: Some("#ebdbb2".into()),
        cursor: Some("#ebdbb2".into()),
        selection_background: Some("#665c54".into()),
        palette: [
            "#282828", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286", "#689d6a",
            "#a89984", "#928374", "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b",
            "#8ec07c", "#ebdbb2",
        ]
        .map(|c| Some(c.to_string())),
        font_family: None,
        font_size: None,
    }
}

/// Nord, as nordtheme/xresources maps its palette onto a terminal, and
/// nord2 for the selection, as Nord's own ports select.
fn nord() -> ImportedTheme {
    ImportedTheme {
        background: Some("#2e3440".into()),
        foreground: Some("#d8dee9".into()),
        cursor: Some("#d8dee9".into()),
        selection_background: Some("#434c5e".into()),
        palette: [
            "#3b4252", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#88c0d0",
            "#e5e9f0", "#4c566a", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead",
            "#8fbcbb", "#eceff4",
        ]
        .map(|c| Some(c.to_string())),
        font_family: None,
        font_size: None,
    }
}

/// A theme Mirador carries by name: what `themeSource` calls it, its
/// terminal colors (and font, for one), and the app colors picked for it.
pub struct NamedTheme {
    pub name: &'static str,
    pub terminal: fn() -> ImportedTheme,
    pub ui: fn() -> UiColors,
}

/// Every named theme. Adding one is an entry here: importing it, its app
/// colors, the Settings pane's choices and the readability tests all read
/// this list.
pub const NAMED_THEMES: &[NamedTheme] = &[
    NamedTheme { name: "devaslife", terminal: devaslife, ui: ui::devaslife_ui },
    NamedTheme { name: "catppuccin-latte", terminal: catppuccin_latte, ui: ui::catppuccin_latte_ui },
    NamedTheme { name: "tokyo-night", terminal: tokyo_night, ui: ui::tokyo_night_ui },
    NamedTheme { name: "gruvbox-dark", terminal: gruvbox_dark, ui: ui::gruvbox_dark_ui },
    NamedTheme { name: "nord", terminal: nord, ui: ui::nord_ui },
];

fn named_theme(name: &str) -> Option<&'static NamedTheme> {
    NAMED_THEMES.iter().find(|t| t.name == name)
}

/// Resolves the user config into the runtime config the frontend consumes.
pub fn resolve(cfg: &Config) -> ResolvedConfig {
    let theme = import_theme(cfg);
    let imported_any = theme.is_some();
    let imported = theme.unwrap_or_default();

    let mut colors = builtin_colors();
    apply_imported(&mut colors, &imported);
    if let Some(o) = &cfg.colors {
        apply_overrides(&mut colors, o);
    }
    // The app's colors: builtin's or a named theme's own while the terminal
    // background is still theirs; a background of any other origin (an
    // import, an override) gets colors derived to match it.
    let named = cfg
        .theme_source
        .as_deref()
        .and_then(named_theme)
        .filter(|t| (t.terminal)().background.as_ref() == Some(&colors.background));
    colors.ui = if !imported_any && colors.background == builtin_colors().background {
        ui::builtin_ui()
    } else if let Some(t) = named {
        (t.ui)()
    } else {
        ui::derive_ui(&colors)
    };

    let mut keybindings = default_keybindings();
    for (accel, action) in &cfg.keybindings {
        if action.is_empty() || action == "none" {
            keybindings.remove(accel);
        } else {
            keybindings.insert(accel.clone(), action.clone());
        }
    }

    ResolvedConfig {
        font_family: cfg
            .font_family
            .clone()
            .or(imported.font_family)
            .unwrap_or_else(|| default_font_family().into()),
        // Outside 6–72 a terminal is unreadable or a few cells wide.
        font_size: cfg
            .font_size
            .or(imported.font_size)
            .unwrap_or(13.0)
            .clamp(zoom::FONT_SIZE_MIN, zoom::FONT_SIZE_MAX),
        // A scale of 0, below or NaN is no size at all: the standard one.
        ui_scale: cfg
            .ui_scale
            .filter(|s| s.is_finite() && *s > 0.0)
            .map_or(1.0, |s| s.clamp(zoom::UI_SCALE_MIN, zoom::UI_SCALE_MAX)),
        scrollback: cfg.scrollback.unwrap_or(10_000),
        mac_option_is_meta: cfg.mac_option_is_meta.unwrap_or(false),
        colors,
        keybindings,
        custom_commands: cfg.custom_commands.clone(),
        agent_roles: agent_roles_in(cfg),
        agents_per_tab: match cfg.agents_per_tab {
            Some(n @ (4 | 6 | 9)) => n as u8,
            _ => 4,
        },
        team_cost_warn_usd: cfg.team_cost_warn_usd.filter(|n| n.is_finite() && *n > 0.0).unwrap_or(0.5),
        agent_click: match cfg.agent_click.as_deref() {
            Some("pane") => AgentClick::Pane,
            _ => AgentClick::Wall,
        },
        editor_opens_in: opens_in(cfg.editor_opens_in.as_deref(), OpensIn::Tab),
        diff_opens_in: opens_in(cfg.diff_opens_in.as_deref(), OpensIn::Split),
        graph_opens_in: opens_in(cfg.graph_opens_in.as_deref(), OpensIn::Split),
        markdown_click: match cfg.markdown_click.as_deref() {
            Some("view") => MarkdownClick::View,
            _ => MarkdownClick::Reveal,
        },
        markdown_opens_in: opens_in(cfg.markdown_opens_in.as_deref(), OpensIn::Split),
        external_editor: cfg
            .external_editor
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .unwrap_or(crate::external_editor::DEFAULT)
            .to_string(),
        // A hand-edited width out of range is brought into it, as fontSize
        // is, rather than ignored: the nearest width is what was meant.
        sidebar_width: cfg
            .sidebar_width
            .map_or(SIDEBAR_WIDTH_DEFAULT, |w| w.clamp(*SIDEBAR_WIDTH.start(), *SIDEBAR_WIDTH.end())),
        sidebar_gpu: cfg.sidebar_gpu.unwrap_or(true),
        file_tree_icons: cfg.file_tree_icons.unwrap_or(true),
        focus_rail_width: cfg
            .focus_rail_width
            .map(|w| w.clamp(*FOCUS_RAIL_WIDTH.start(), *FOCUS_RAIL_WIDTH.end())),
        focus_rail_position: match cfg.focus_rail_position.as_deref() {
            Some("top") => RailPosition::Top,
            Some("bottom") => RailPosition::Bottom,
            _ => RailPosition::Right,
        },
        agent_message_color: agent_message_color(cfg.agent_message_color.as_ref()),
    }
}

/// The default color of a received message: a mid violet that reads on a
/// light and a dark terminal alike, 4.23:1 against #ffffff and 3.94:1
/// against #1e1e1e (WCAG contrast; 3:1 is the floor for large text).
pub const AGENT_MESSAGE_COLOR: &str = "#8b5cf6";

/// `agentMessageColor` as the page uses it: `#rrggbb`, lowercased, the
/// one form xterm takes for a decoration's color (`#rgb` is spelled out),
/// or `None` when turned off; unset or anything else is the default.
fn agent_message_color(value: Option<&serde_json::Value>) -> Option<String> {
    use serde_json::Value;
    match value {
        Some(Value::Bool(false)) => None,
        Some(Value::String(s)) if s.trim() == "none" => None,
        Some(Value::String(s)) if is_hex_color(s.trim()) => {
            let hex = s.trim()[1..].to_lowercase();
            Some(match hex.len() {
                3 => hex.chars().fold("#".to_string(), |out, c| format!("{out}{c}{c}")),
                _ => format!("#{hex}"),
            })
        }
        _ => Some(AGENT_MESSAGE_COLOR.into()),
    }
}

/// `#rgb` or `#rrggbb`.
fn is_hex_color(s: &str) -> bool {
    s.strip_prefix('#')
        .is_some_and(|hex| matches!(hex.len(), 3 | 6) && hex.chars().all(|c| c.is_ascii_hexdigit()))
}

/// "tab" or "split"; anything else, or nothing, is `default`.
fn opens_in(value: Option<&str>, default: OpensIn) -> OpensIn {
    match value {
        Some("tab") => OpensIn::Tab,
        Some("split") => OpensIn::Split,
        _ => default,
    }
}

/// The usable roles: named, and the first of any repeated name, so a role
/// name always means one thing to the palette, the CLI and a restore.
fn agent_roles_in(cfg: &Config) -> Vec<AgentRole> {
    let mut roles: Vec<AgentRole> = Vec::new();
    for role in &cfg.agent_roles {
        let name = role.name.trim();
        if name.is_empty() || roles.iter().any(|r| r.name == name) {
            continue;
        }
        let present = |v: &Option<String>| v.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(String::from);
        roles.push(AgentRole {
            name: name.to_string(),
            model: present(&role.model),
            effort: present(&role.effort),
            profile: present(&role.profile),
            prompt: present(&role.prompt),
            way: present(&role.way),
            description: present(&role.description),
            ..role.clone()
        });
    }
    roles
}

/// The usable computers: a name `roles::is_name` takes and no earlier one
/// has, and a host and a directory, each trimmed. The rest are dropped,
/// as unusable roles are, so a name means one computer everywhere.
pub fn computers_in(cfg: &Config) -> Vec<Computer> {
    let mut computers: Vec<Computer> = Vec::new();
    for c in &cfg.computers {
        let c = Computer { name: c.name.trim().into(), host: c.host.trim().into(), dir: c.dir.trim().into() };
        if !crate::roles::is_name(&c.name) || c.host.is_empty() || c.dir.is_empty() || computers.iter().any(|k| k.name == c.name) {
            continue;
        }
        computers.push(c);
    }
    computers
}

/// The team shops: the official one, then each saved one with a name
/// `roles::is_name` takes and a URL `shop::check_url` does, each trimmed,
/// that no earlier shop has. The rest are dropped, as computers are.
pub fn shops_in(cfg: &Config) -> Vec<Shop> {
    let mut shops = vec![Shop { name: crate::shop::OFFICIAL_NAME.into(), url: crate::shop::OFFICIAL_URL.into() }];
    for s in &cfg.shops {
        let s = Shop { name: s.name.trim().into(), url: s.url.trim().into() };
        if !crate::roles::is_name(&s.name)
            || crate::shop::check_url(&s.url).is_err()
            || shops.iter().any(|k| k.name == s.name || k.url == s.url)
        {
            continue;
        }
        shops.push(s);
    }
    shops
}

/// The usable Claude accounts: a directory, `~` expanded, that is
/// absolute — anything else would be relative to wherever the app runs —
/// and that no earlier entry names, each field trimmed. A name may be
/// blank: the account is then labelled by what it is signed in to.
pub fn claude_accounts_in(cfg: &Config) -> Vec<ClaudeAccount> {
    let mut accounts: Vec<ClaudeAccount> = Vec::new();
    for a in &cfg.claude_accounts {
        let Some(dir) = expand_tilde(a.config_dir.trim()) else { continue };
        let same = |k: &ClaudeAccount| Path::new(&k.config_dir).components().eq(Path::new(&dir).components());
        if !Path::new(&dir).is_absolute() || accounts.iter().any(same) {
            continue;
        }
        accounts.push(ClaudeAccount { name: a.name.trim().into(), config_dir: dir });
    }
    accounts
}

/// The name of the saved computer a remote pane on `host`, in `dir`, is
/// on, to say where something would start: the one saved with that host
/// and that directory. None otherwise, and the host says it then: with
/// two computers on one host, a host alone could name the wrong one.
pub fn computer_label(cfg: &Config, host: &str, dir: &str) -> Option<String> {
    let host = host.trim();
    computers_in(cfg).into_iter().find(|c| c.host == host && c.dir == dir).map(|c| c.name)
}

/// The usable computer called `name`, as `--on <name>` picks one. It goes
/// through [`computers_in`], so an entry the Computers pane would not list
/// is not found here either.
pub fn computer_named(cfg: &Config, name: &str) -> Result<Computer, String> {
    let name = name.trim();
    let computers = computers_in(cfg);
    if let Some(c) = computers.iter().find(|c| c.name == name) {
        return Ok(c.clone());
    }
    let known: Vec<&str> = computers.iter().map(|c| c.name.as_str()).collect();
    Err(if known.is_empty() {
        format!("no computer `{name}` — there are none; add one with `mira computer add` or in the Computers pane")
    } else {
        format!("no computer `{name}` (there are: {})", known.join(", "))
    })
}

/// Where `--on <name>` runs, as (host, directory): the computer's host,
/// in `dir` when `--dir` gives one, else in the computer's own directory.
/// The directory is not quoted here; it reaches a shell only through
/// `ssh::remote_dir`, as the saved one does.
pub fn computer_at(cfg: &Config, name: &str, dir: Option<&str>) -> Result<(String, String), String> {
    let computer = computer_named(cfg, name)?;
    match dir.map(str::trim) {
        None => Ok((computer.host, computer.dir)),
        Some("") => Err(format!("a directory on `{}` cannot be blank", computer.name)),
        Some(dir) => Ok((computer.host, dir.into())),
    }
}

/// The usable `agentRoles`, read from the config on disk now. Only part
/// of the roles a pane sees — `roles::catalog` adds the role files.
pub fn agent_roles() -> Vec<AgentRole> {
    agent_roles_in(&load().0)
}

fn import_theme(cfg: &Config) -> Option<ImportedTheme> {
    let source = cfg.theme_source.as_deref().unwrap_or("auto");
    if let Some(t) = named_theme(source) {
        return Some((t.terminal)());
    }
    match source {
        "ghostty" => ghostty::import(),
        "wezterm" => wezterm::import(cfg.wezterm_scheme.as_deref()?),
        "builtin" | "none" => None,
        // auto: use Ghostty's config when the user has one (cmux-parity behavior)
        _ => {
            if ghostty::user_config_path().exists() {
                ghostty::import()
            } else {
                None
            }
        }
    }
}

fn apply_imported(colors: &mut ResolvedColors, t: &ImportedTheme) {
    if let Some(v) = &t.background {
        colors.background = v.clone();
    }
    if let Some(v) = &t.foreground {
        colors.foreground = v.clone();
    }
    if let Some(v) = &t.cursor {
        colors.cursor = v.clone();
    }
    if let Some(v) = &t.selection_background {
        colors.selection_background = v.clone();
    }
    for (i, c) in t.palette.iter().enumerate() {
        if let Some(c) = c {
            colors.palette[i] = c.clone();
        }
    }
}

fn apply_overrides(colors: &mut ResolvedColors, o: &ColorOverrides) {
    if let Some(v) = &o.background {
        colors.background = v.clone();
    }
    if let Some(v) = &o.foreground {
        colors.foreground = v.clone();
    }
    if let Some(v) = &o.cursor {
        colors.cursor = v.clone();
    }
    if let Some(v) = &o.selection_background {
        colors.selection_background = v.clone();
    }
    if let Some(p) = &o.palette {
        for (i, c) in p.iter().enumerate().take(16) {
            colors.palette[i] = c.clone();
        }
    }
}

/// Normalizes color forms found in terminal configs to `#rrggbb`.
pub(crate) fn normalize_color(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let hex = raw.strip_prefix('#').unwrap_or(raw);
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(format!("#{}", hex.to_lowercase()));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Find is Cmd+F on macOS and Ctrl+Shift+F elsewhere, where plain
    /// Ctrl+F must keep reaching the shell as forward-char.
    #[test]
    fn find_is_bound_without_taking_ctrl_f_from_the_shell() {
        let keys = default_keybindings();
        if cfg!(target_os = "macos") {
            assert_eq!(keys.get("mod+f").map(String::as_str), Some("find"));
        } else {
            assert_eq!(keys.get("ctrl+shift+f").map(String::as_str), Some("find"));
            assert_eq!(keys.get("ctrl+f"), None);
        }
    }

    /// A computer missing a field, or one that cannot be used, is dropped;
    /// the file still loads, and every other setting with it.
    #[test]
    fn a_bad_computer_is_dropped_not_the_whole_file() {
        let text = r#"{
            "fontSize": 15,
            "computers": [
                { "name": " box ", "host": "devbox", "dir": "~/work" },
                { "name": "nodir", "host": "devbox" },
                { "name": "box", "host": "other", "dir": "~/x" },
                { "name": "my box", "host": "devbox", "dir": "~/w" }
            ]
        }"#;
        let cfg: Config = serde_json::from_str(text).expect("the file still parses");
        assert_eq!(cfg.font_size, Some(15.0));
        assert_eq!(computers_in(&cfg), vec![Computer { name: "box".into(), host: "devbox".into(), dir: "~/work".into() }]);
    }

    /// The official shop comes first and stays; a saved shop with a bad
    /// name or URL, or one an earlier shop has, is dropped.
    #[test]
    fn the_official_shop_is_listed_first_and_bad_shops_are_dropped() {
        let text = r#"{
            "fontSize": 15,
            "shops": [
                { "name": " acme ", "url": " git@git.acme.example:teams/shop.git " },
                { "name": "nourl" },
                { "name": "acme", "url": "https://other.example/shop" },
                { "name": "again", "url": "git@git.acme.example:teams/shop.git" },
                { "name": "mirador-teams", "url": "https://fork.example/mirador-teams" },
                { "name": "copy", "url": "https://github.com/SuperHomer/mirador-teams" },
                { "name": "local", "url": "/srv/shop.git" },
                { "name": "my shop", "url": "https://x.example/shop" }
            ]
        }"#;
        let cfg: Config = serde_json::from_str(text).expect("the file still parses");
        assert_eq!(cfg.font_size, Some(15.0));
        let shop = |name: &str, url: &str| Shop { name: name.into(), url: url.into() };
        assert_eq!(
            shops_in(&cfg),
            [shop("mirador-teams", "https://github.com/SuperHomer/mirador-teams"), shop("acme", "git@git.acme.example:teams/shop.git")]
        );
        assert_eq!(shops_in(&Config::default()).len(), 1, "the official shop with none saved");
    }

    /// A Claude account with no directory, a relative one, or one an
    /// earlier entry names (however it is spelled) is dropped; `~` expands.
    #[test]
    fn a_bad_claude_account_is_dropped_not_the_whole_file() {
        let work = std::env::temp_dir().join("claude-work");
        let text = serde_json::json!({
            "fontSize": 15,
            "claudeAccounts": [
                { "name": " Work ", "configDir": format!(" {} ", work.display()) },
                { "name": "Again", "configDir": format!("{}/", work.display()) },
                { "name": "No dir" },
                { "name": "Relative", "configDir": "claude-x" },
                { "configDir": "~/.claude-personal" },
            ],
        });
        let cfg: Config = serde_json::from_value(text).expect("the file still parses");
        assert_eq!(cfg.font_size, Some(15.0));
        let personal = expand_tilde("~/.claude-personal").expect("a home directory");
        assert_eq!(
            claude_accounts_in(&cfg),
            vec![
                ClaudeAccount { name: "Work".into(), config_dir: work.display().to_string() },
                ClaudeAccount { name: "".into(), config_dir: personal },
            ]
        );
    }

    /// A name finds the usable computer it means, trimmed as the saved one
    /// is; an entry `computers_in` drops is not found, and the error names
    /// the ones there are.
    #[test]
    fn a_computer_is_found_by_its_name() {
        let cfg: Config = serde_json::from_str(
            r#"{ "computers": [
                { "name": "box", "host": "devbox", "dir": "~/work" },
                { "name": "gpu", "host": "gpu.lan", "dir": "/srv" },
                { "name": "nodir", "host": "devbox" }
            ] }"#,
        )
        .unwrap();
        let gpu = Computer { name: "gpu".into(), host: "gpu.lan".into(), dir: "/srv".into() };
        assert_eq!(computer_named(&cfg, "gpu"), Ok(gpu.clone()));
        assert_eq!(computer_named(&cfg, " gpu "), Ok(gpu));
        assert_eq!(computer_named(&cfg, "nodir"), Err("no computer `nodir` (there are: box, gpu)".into()));
        assert_eq!(computer_named(&cfg, "lab"), Err("no computer `lab` (there are: box, gpu)".into()));
    }

    #[test]
    fn a_remote_is_named_by_the_computer_saved_there() {
        let cfg: Config = serde_json::from_str(
            r#"{ "computers": [
                { "name": "box", "host": "devbox", "dir": "~" },
                { "name": "box-work", "host": "devbox", "dir": "~/work" },
                { "name": "gpu", "host": "gpu.lan", "dir": "/srv" }
            ] }"#,
        )
        .unwrap();
        assert_eq!(computer_label(&cfg, "devbox", "~/work").as_deref(), Some("box-work"), "host and directory");
        assert_eq!(computer_label(&cfg, "devbox", "~").as_deref(), Some("box"));
        assert_eq!(computer_label(&cfg, "gpu.lan", "/srv").as_deref(), Some("gpu"));
        assert_eq!(computer_label(&cfg, "devbox", "/elsewhere"), None, "the host alone could name the wrong one");
        assert_eq!(computer_label(&cfg, "lab", "~"), None, "no computer saved there: the host says it");
    }

    /// `--on` alone runs in the computer's saved directory; `--dir` with it
    /// moves only the directory, never the host.
    #[test]
    fn a_computer_runs_in_its_own_directory_unless_another_is_given() {
        let cfg: Config =
            serde_json::from_str(r#"{ "computers": [{ "name": "box", "host": "devbox", "dir": "~/work" }] }"#).unwrap();
        let at = |dir| computer_at(&cfg, "box", dir);
        assert_eq!(at(None), Ok(("devbox".into(), "~/work".into())));
        assert_eq!(at(Some(" ~/other ")), Ok(("devbox".into(), "~/other".into())));
        assert_eq!(at(Some("-odd")), Ok(("devbox".into(), "-odd".into())), "kept literal, for ssh::remote_dir");
        assert_eq!(at(Some("  ")), Err("a directory on `box` cannot be blank".into()));
        assert_eq!(computer_at(&cfg, "lab", Some("/srv")), Err("no computer `lab` (there are: box)".into()));
    }

    #[test]
    fn with_no_computers_the_error_says_how_to_add_one() {
        let err = computer_named(&Config::default(), "box").unwrap_err();
        assert_eq!(err, "no computer `box` — there are none; add one with `mira computer add` or in the Computers pane");
    }

    #[cfg(unix)]
    #[test]
    fn the_runtime_dir_is_the_xdg_one_else_under_home() {
        let dir = |xdg: Option<&str>, home: Option<&str>| runtime_dir_from(xdg.map(String::from), home.map(String::from));
        assert_eq!(dir(Some("/run/user/501"), Some("/home/a")), PathBuf::from("/run/user/501/mirador"));
        assert_eq!(dir(None, Some("/home/a")), PathBuf::from("/home/a/.mirador"));
        assert_eq!(dir(Some(""), Some("/home/a")), PathBuf::from("/home/a/.mirador"), "an empty one is unset");
    }

    #[test]
    fn tilde_expands_against_home() {
        let home = home_dir().expect("a home directory");
        assert_eq!(expand_tilde("~"), Some(home.clone()));
        assert_eq!(expand_tilde("~/code"), Some(format!("{home}/code")));
        // Absolute paths and `~user` pass through; empty means "unset".
        assert_eq!(expand_tilde("/tmp/x"), Some("/tmp/x".into()));
        assert_eq!(expand_tilde("~other/code"), Some("~other/code".into()));
        assert_eq!(expand_tilde(""), None);
    }

    #[test]
    fn default_cwd_is_absent_unless_configured() {
        // `defaultCwd` is opt-in: with no key, new tabs keep the old
        // home-directory behavior.
        assert!(Config::default().default_cwd.is_none());
    }

    #[test]
    fn agent_roles_drop_unnamed_and_repeated_entries() {
        let cfg: Config = serde_json::from_str(
            r#"{ "agentRoles": [
                { "name": "planner", "model": "opus", "effort": " max ", "prompt": "Plan, never edit." },
                { "name": " coder ", "model": " ", "effort": "", "prompt": "" },
                { "name": "", "model": "haiku" },
                { "name": "planner", "model": "haiku" }
            ] }"#,
        )
        .unwrap();
        let roles = agent_roles_in(&cfg);
        assert_eq!(roles.len(), 2);
        assert_eq!(roles[0].name, "planner");
        assert_eq!(roles[0].model.as_deref(), Some("opus"));
        assert_eq!(roles[0].effort.as_deref(), Some("max"));
        assert_eq!(roles[1], AgentRole { name: "coder".into(), ..Default::default() });
        assert!(agent_roles_in(&Config::default()).is_empty());
    }

    #[test]
    fn persist_sessions_is_on_unless_turned_off() {
        assert!(persist_sessions_in(&Config::default()));
        let on: Config = serde_json::from_str(r#"{ "persistSessions": true }"#).unwrap();
        assert!(persist_sessions_in(&on));
        let off: Config = serde_json::from_str(r#"{ "persistSessions": false }"#).unwrap();
        assert!(!persist_sessions_in(&off));
    }

    #[test]
    fn the_system_folder_is_refused_unless_allowed() {
        assert!(!allow_system_folder_in(&Config::default()));
        let on: Config = serde_json::from_str(r#"{ "allowSystemFolder": true }"#).unwrap();
        assert!(allow_system_folder_in(&on));
        let off: Config = serde_json::from_str(r#"{ "allowSystemFolder": false }"#).unwrap();
        assert!(!allow_system_folder_in(&off));
    }

    #[test]
    fn setting_agents_per_tab_changes_only_that_key() {
        let dir = std::env::temp_dir().join(format!("mirador-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("mirador").join("mirador.json");

        // No file yet: it is made, with the one key.
        set_agents_per_tab_in(&path, 6).unwrap();
        let read = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(read(), serde_json::json!({ "agentsPerTab": 6 }));

        // Every other key stays as it was, in its place, unknown ones too.
        std::fs::write(&path, r#"{ "zeta": 1, "fontSize": 15, "agentsPerTab": 4, "somethingNew": { "a": [1, 2] } }"#).unwrap();
        set_agents_per_tab_in(&path, 9).unwrap();
        let cfg = read();
        assert_eq!(cfg, serde_json::json!({ "zeta": 1, "fontSize": 15, "agentsPerTab": 9, "somethingNew": { "a": [1, 2] } }));
        let keys: Vec<&String> = cfg.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["zeta", "fontSize", "agentsPerTab", "somethingNew"]);

        // Anything but 4, 6 or 9 is refused, and the file is left alone.
        assert!(set_agents_per_tab_in(&path, 5).is_err());
        assert!(set_agents_per_tab_in(&path, 0).is_err());
        assert_eq!(read()["agentsPerTab"], 9);
        // So is a file that does not parse.
        std::fs::write(&path, "{ broken").unwrap();
        assert!(set_agents_per_tab_in(&path, 4).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ broken");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn team_cost_warn_usd_is_a_positive_number() {
        let warn = |json: &str| resolve(&serde_json::from_str(json).unwrap()).team_cost_warn_usd;
        assert_eq!(warn("{}"), 0.5);
        assert_eq!(warn(r#"{ "teamCostWarnUsd": 2 }"#), 2.0);
        assert_eq!(warn(r#"{ "teamCostWarnUsd": 0.05 }"#), 0.05);
        assert_eq!(warn(r#"{ "teamCostWarnUsd": 0 }"#), 0.5);
        assert_eq!(warn(r#"{ "teamCostWarnUsd": -1 }"#), 0.5);
        // JSON cannot say these, but a Config built in code can.
        for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let cfg = Config { team_cost_warn_usd: Some(n), ..Default::default() };
            assert_eq!(resolve(&cfg).team_cost_warn_usd, 0.5, "{n}");
        }
    }

    #[test]
    fn widths_are_the_default_or_kept_to_their_range() {
        let resolved = |json: &str| resolve(&serde_json::from_str(json).unwrap());
        assert_eq!(resolved("{}").sidebar_width, 248);
        assert_eq!(resolved(r#"{ "sidebarWidth": 320 }"#).sidebar_width, 320);
        assert_eq!(resolved(r#"{ "sidebarWidth": 20 }"#).sidebar_width, 160);
        assert_eq!(resolved(r#"{ "sidebarWidth": 5000 }"#).sidebar_width, 600);
        // Unset, the rail is the layout's own default, not a width.
        assert_eq!(resolved("{}").focus_rail_width, None);
        assert_eq!(resolved(r#"{ "focusRailWidth": 520 }"#).focus_rail_width, Some(520));
        assert_eq!(resolved(r#"{ "focusRailWidth": 150 }"#).focus_rail_width, Some(150));
        assert_eq!(resolved(r#"{ "focusRailWidth": 1 }"#).focus_rail_width, Some(150));
        assert_eq!(resolved(r#"{ "focusRailWidth": 99999 }"#).focus_rail_width, Some(1600));
    }

    #[test]
    fn the_rail_is_on_the_right_unless_set_to_top_or_bottom() {
        let position = |json: &str| resolve(&serde_json::from_str(json).unwrap()).focus_rail_position;
        assert_eq!(position("{}"), RailPosition::Right);
        assert_eq!(position(r#"{ "focusRailPosition": "right" }"#), RailPosition::Right);
        assert_eq!(position(r#"{ "focusRailPosition": "top" }"#), RailPosition::Top);
        assert_eq!(position(r#"{ "focusRailPosition": "bottom" }"#), RailPosition::Bottom);
        // A value it does not know is the default, not a failed file.
        assert_eq!(position(r#"{ "focusRailPosition": "off" }"#), RailPosition::Right);
        assert_eq!(position(r#"{ "focusRailPosition": "left" }"#), RailPosition::Right);
        assert_eq!(position(r#"{ "focusRailPosition": "Top" }"#), RailPosition::Right);
    }

    #[test]
    fn received_messages_are_violet_unless_set_to_a_color_or_none() {
        let color = |value: &str| {
            let json = format!("{{ \"agentMessageColor\": {value} }}");
            resolve(&serde_json::from_str(&json).unwrap()).agent_message_color
        };
        let violet = Some("#8b5cf6".to_string());
        assert_eq!(resolve(&Config::default()).agent_message_color, violet);
        assert_eq!(color("\"#E0700B\""), Some("#e0700b".into()));
        assert_eq!(color("\"#0af\""), Some("#00aaff".into()));
        assert_eq!(color("\"none\""), None);
        assert_eq!(color("false"), None);
        // A value it does not take is the default, not a failed file.
        for bad in ["\"violet\"", "\"#12345\"", "\"8b5cf6\"", "\"#ggg\"", "\"\"", "true", "12", "null"] {
            assert_eq!(color(bad), violet, "{bad}");
        }
    }

    #[test]
    fn agents_per_tab_is_4_6_or_9() {
        let per_tab = |json: &str| resolve(&serde_json::from_str(json).unwrap()).agents_per_tab;
        assert_eq!(per_tab(r#"{ "agentsPerTab": 6 }"#), 6);
        assert_eq!(per_tab(r#"{ "agentsPerTab": 9 }"#), 9);
        assert_eq!(per_tab(r#"{ "agentsPerTab": 5 }"#), 4);
        assert_eq!(per_tab(r#"{ "agentsPerTab": 0 }"#), 4);
        assert_eq!(per_tab("{}"), 4);
    }

    #[test]
    fn the_editor_opens_in_a_tab_and_diffs_and_graphs_in_a_split_unless_set() {
        let cfg = |json: &str| resolve(&serde_json::from_str(json).unwrap());
        let defaults = cfg("{}");
        assert_eq!(
            (defaults.editor_opens_in, defaults.diff_opens_in, defaults.graph_opens_in),
            (OpensIn::Tab, OpensIn::Split, OpensIn::Split)
        );
        let set = cfg(r#"{ "editorOpensIn": "split", "diffOpensIn": "tab", "graphOpensIn": "tab" }"#);
        assert_eq!((set.editor_opens_in, set.diff_opens_in, set.graph_opens_in), (OpensIn::Split, OpensIn::Tab, OpensIn::Tab));
        // A bad value is the default, not a broken config.
        let bad = cfg(r#"{ "editorOpensIn": "window", "diffOpensIn": "Tab", "graphOpensIn": "pane" }"#);
        assert_eq!((bad.editor_opens_in, bad.diff_opens_in, bad.graph_opens_in), (OpensIn::Tab, OpensIn::Split, OpensIn::Split));
    }

    #[test]
    fn a_markdown_click_reveals_and_a_viewed_one_opens_in_a_split_unless_set() {
        let cfg = |json: &str| resolve(&serde_json::from_str(json).unwrap());
        let defaults = cfg("{}");
        assert_eq!((defaults.markdown_click, defaults.markdown_opens_in), (MarkdownClick::Reveal, OpensIn::Split));
        let set = cfg(r#"{ "markdownClick": "view", "markdownOpensIn": "tab" }"#);
        assert_eq!((set.markdown_click, set.markdown_opens_in), (MarkdownClick::View, OpensIn::Tab));
        let revealed = cfg(r#"{ "markdownClick": "reveal", "markdownOpensIn": "split" }"#);
        assert_eq!((revealed.markdown_click, revealed.markdown_opens_in), (MarkdownClick::Reveal, OpensIn::Split));
        // A bad value is the default, and costs only itself.
        let bad = cfg(r#"{ "markdownClick": "View", "markdownOpensIn": "window", "fontSize": 15 }"#);
        assert_eq!((bad.markdown_click, bad.markdown_opens_in, bad.font_size), (MarkdownClick::Reveal, OpensIn::Split, 15.0));
    }

    #[test]
    fn agent_click_is_the_wall_unless_set_to_pane() {
        let click = |json: &str| resolve(&serde_json::from_str(json).unwrap()).agent_click;
        assert_eq!(click(r#"{ "agentClick": "pane" }"#), AgentClick::Pane);
        assert_eq!(click(r#"{ "agentClick": "wall" }"#), AgentClick::Wall);
        assert_eq!(click("{}"), AgentClick::Wall);
        assert_eq!(click(r#"{ "agentClick": "zoom" }"#), AgentClick::Wall);
        // A bad value costs only itself, not the rest of the file.
        let cfg: Config =
            serde_json::from_str(r#"{ "agentClick": "zoom", "fontSize": 15 }"#).unwrap();
        assert_eq!(resolve(&cfg).font_size, 15.0);
    }

    #[test]
    fn the_sidebar_shows_gpus_unless_set_to_false() {
        let gpu = |json: &str| resolve(&serde_json::from_str(json).unwrap()).sidebar_gpu;
        assert!(gpu("{}"));
        assert!(!gpu(r#"{ "sidebarGpu": false }"#));
        assert!(gpu(r#"{ "sidebarGpu": true }"#));
    }

    #[test]
    fn a_file_tree_has_icons_unless_set_to_false() {
        let icons = |json: &str| resolve(&serde_json::from_str(json).unwrap()).file_tree_icons;
        assert!(icons("{}"));
        assert!(!icons(r#"{ "fileTreeIcons": false }"#));
        assert!(icons(r#"{ "fileTreeIcons": true }"#));
    }

    #[test]
    fn defaults_resolve_without_config() {
        let resolved = resolve(&Config {
            theme_source: Some("builtin".into()),
            ..Default::default()
        });
        assert_eq!(resolved.colors.background, "#1e1e2e");
        assert_eq!(resolved.colors.palette.len(), 16);
        assert_eq!(resolved.font_size, 13.0);
        // Option must type [ ] { } | on non-US Mac layouts by default.
        assert!(!resolved.mac_option_is_meta);
        // The accelerator differs per platform (Cmd vs Ctrl+Shift); the
        // action set does not.
        assert!(resolved.keybindings.values().any(|a| a == "new_tab"));
    }

    #[test]
    fn explicit_overrides_beat_defaults() {
        let cfg = Config {
            theme_source: Some("builtin".into()),
            font_size: Some(15.0),
            mac_option_is_meta: Some(true),
            colors: Some(ColorOverrides {
                background: Some("#000000".into()),
                ..Default::default()
            }),
            keybindings: [
                ("mod+t".to_string(), "split_right".to_string()),
                ("mod+w".to_string(), "none".to_string()),
            ]
            .into(),
            ..Default::default()
        };
        let resolved = resolve(&cfg);
        assert_eq!(resolved.font_size, 15.0);
        assert!(resolved.mac_option_is_meta);
        assert_eq!(resolved.colors.background, "#000000");
        assert_eq!(resolved.keybindings["mod+t"], "split_right");
        assert!(!resolved.keybindings.contains_key("mod+w"));
    }

    /// A config written before the swaps had keys — the starter file lists
    /// the defaults of its day — still gets them: defaults are merged under
    /// whatever the file binds, never replaced by it.
    #[test]
    fn a_config_from_before_the_swaps_gets_their_keys() {
        let old: HashMap<String, String> = default_keybindings()
            .into_iter()
            .filter(|(_, action)| !action.starts_with("swap_"))
            .collect();
        let resolved = resolve(&Config {
            keybindings: old,
            ..Default::default()
        });
        for d in ["left", "right", "up", "down"] {
            let action = format!("swap_{d}");
            assert!(resolved.keybindings.values().any(|a| *a == action), "{action}");
        }
    }

    #[test]
    fn font_size_is_kept_to_6_to_72() {
        let size = |json: &str| resolve(&serde_json::from_str(json).unwrap()).font_size;
        assert_eq!(size(r#"{ "fontSize": 73 }"#), 72.0);
        assert_eq!(size(r#"{ "fontSize": 2 }"#), 6.0);
        assert_eq!(size(r#"{ "fontSize": 12.5 }"#), 12.5);
    }

    #[test]
    fn ui_scale_is_1_unless_set_and_kept_to_its_range() {
        let scale = |json: &str| resolve(&serde_json::from_str(json).unwrap()).ui_scale;
        assert_eq!(scale("{}"), 1.0);
        assert_eq!(scale(r#"{ "uiScale": 1.25 }"#), 1.25);
        assert_eq!(scale(r#"{ "uiScale": 3 }"#), 1.5);
        assert_eq!(scale(r#"{ "uiScale": 0.5 }"#), 0.75);
        assert_eq!(scale(r#"{ "uiScale": 0 }"#), 1.0);
        assert_eq!(scale(r#"{ "uiScale": -2 }"#), 1.0);
    }

    #[test]
    fn devaslife_sets_its_colors_and_font() {
        let resolved = resolve(&serde_json::from_str(r#"{ "themeSource": "devaslife" }"#).unwrap());
        // As the friend's .itermcolors has them, Ansi 0 to 15.
        let palette = [
            "#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#eee8d5",
            "#002b36", "#cb4b16", "#586e75", "#657b83", "#839496", "#6c71c4", "#93a1a1", "#fdf6e3",
        ];
        assert_eq!(resolved.colors.palette, palette);
        assert_eq!(resolved.colors.background, "#001b21");
        assert_eq!(resolved.colors.foreground, "#839496");
        assert_eq!(resolved.colors.cursor, "#839496");
        assert_eq!(resolved.colors.selection_background, "#073642");
        assert_eq!(resolved.font_size, 12.0);
        assert_eq!(resolved.font_family, format!("Monaco, {}", default_font_family()));
    }

    #[test]
    fn the_app_takes_its_colors_from_the_theme() {
        let ui = |json: &str| resolve(&serde_json::from_str(json).unwrap()).colors.ui;
        assert_eq!(ui(r#"{ "themeSource": "builtin" }"#), ui::builtin_ui());
        assert_eq!(ui(r#"{ "themeSource": "devaslife" }"#), ui::devaslife_ui());
        // A background of the user's own gets colors derived to match it,
        // over builtin or devaslife alike.
        for source in ["builtin", "devaslife"] {
            let derived = ui(&format!(r##"{{ "themeSource": "{source}", "colors": {{ "background": "#0b1020" }} }}"##));
            assert_eq!(derived.bg, "#0b1020", "{source}");
            assert_ne!(derived, ui::builtin_ui());
        }
        // Another terminal color changed leaves builtin's app colors alone.
        assert_eq!(ui(r##"{ "themeSource": "builtin", "colors": { "foreground": "#ffffff" } }"##), ui::builtin_ui());
    }

    /// Holds a named theme to values typed from its upstream files: the
    /// terminal's four colours and 16 ANSI, every app role (all but the
    /// tints and find matches, which are mixed, not taken), the needs-you
    /// ink, the hues.
    fn assert_named_theme(name: &str, terminal: [&str; 4], ansi: [&str; 16], roles: &[(&str, &str)], hues: [&str; 8]) {
        let c = resolve(&serde_json::from_str(&format!(r#"{{ "themeSource": "{name}" }}"#)).unwrap()).colors;
        assert_eq!([&*c.background, &*c.foreground, &*c.cursor, &*c.selection_background], terminal, "{name}: terminal");
        assert_eq!(c.palette, ansi, "{name}: ANSI");
        assert_eq!(c.ui.categorical, hues, "{name}: hues");
        let ui = serde_json::to_value(&c.ui).unwrap();
        for (role, want) in roles {
            assert_eq!(ui[role], *want, "{name}: {role}");
        }
        // No role left unpinned.
        for role in ui.as_object().unwrap().keys().filter(|k| !k.starts_with("tint") && !k.starts_with("find") && *k != "categorical") {
            assert!(roles.iter().any(|(r, _)| r == role), "{name}: {role} not pinned");
        }
    }

    #[test]
    fn catppuccin_latte_is_upstreams() {
        assert_named_theme(
            "catppuccin-latte",
            // catppuccin/ghostty themes/catppuccin-latte.conf
            ["#eff1f5", "#4c4f69", "#dc8a78", "#d8dae1"],
            [
                "#5c5f77", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#ea76cb", "#179299", "#acb0be",
                "#6c6f85", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#ea76cb", "#179299", "#bcc0cc",
            ],
            // catppuccin/palette palette.json, latte
            &[
                ("bg", "#eff1f5"),             // base
                ("bgAlt", "#e6e9ef"),          // mantle
                ("surface", "#ccd0da"),        // surface0
                ("overlay", "#bcc0cc"),        // surface1
                ("text", "#4c4f69"),           // text
                ("subtext", "#6c6f85"),        // subtext0
                ("muted", "#9ca0b0"),          // overlay0
                ("accent", "#1e66f5"),         // blue
                ("statusWorking", "#1e66f5"),  // blue
                ("statusNeedsYou", "#fe640b"), // peach
                ("statusIdle", "#40a02b"),     // green
                ("statusBackground", "#179299"), // teal
                ("danger", "#d20f39"),         // red
                ("warn", "#df8e1d"),           // yellow
                ("merged", "#8839ef"),         // mauve
                ("onNeedsYou", "#000000"),     // by contrast: mantle and text do not read on peach
            ],
            // blue, green, yellow, red, mauve, teal, peach, lavender
            ["#1e66f5", "#40a02b", "#df8e1d", "#d20f39", "#8839ef", "#179299", "#fe640b", "#7287fd"],
        );
    }

    #[test]
    fn tokyo_night_is_upstreams() {
        assert_named_theme(
            "tokyo-night",
            // folke/tokyonight.nvim extras/ghostty/tokyonight_night
            ["#1a1b26", "#c0caf5", "#c0caf5", "#283457"],
            [
                "#15161e", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#a9b1d6",
                "#414868", "#ff899d", "#9fe044", "#faba4a", "#8db0ff", "#c7a9ff", "#a4daff", "#c0caf5",
            ],
            // lua/tokyonight/colors/storm.lua, with night.lua's backgrounds
            &[
                ("bg", "#1a1b26"),             // bg (night)
                ("bgAlt", "#16161e"),          // bg_dark (night)
                ("surface", "#292e42"),        // bg_highlight
                ("overlay", "#3b4261"),        // fg_gutter
                ("text", "#c0caf5"),           // fg
                ("subtext", "#a9b1d6"),        // fg_dark
                ("muted", "#565f89"),          // comment
                ("accent", "#7aa2f7"),         // blue
                ("statusWorking", "#7aa2f7"),  // blue
                ("statusNeedsYou", "#ff9e64"), // orange
                ("statusIdle", "#9ece6a"),     // green
                ("statusBackground", "#7dcfff"), // cyan
                ("danger", "#f7768e"),         // red
                ("warn", "#e0af68"),           // yellow
                ("merged", "#bb9af7"),         // magenta
                ("onNeedsYou", "#16161e"),     // bg_dark, by contrast
            ],
            // blue, green, yellow, red, magenta, cyan, orange, purple
            ["#7aa2f7", "#9ece6a", "#e0af68", "#f7768e", "#bb9af7", "#7dcfff", "#ff9e64", "#9d7cd8"],
        );
    }

    #[test]
    fn gruvbox_dark_is_upstreams() {
        assert_named_theme(
            "gruvbox-dark",
            // morhetz/gruvbox colors/gruvbox.vim (and gruvbox-contrib's
            // xresources/gruvbox-dark.xresources): bg0, fg1, the cursor in
            // fg1, the selection in bg3 as Visual is.
            ["#282828", "#ebdbb2", "#ebdbb2", "#665c54"],
            [
                "#282828", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286", "#689d6a", "#a89984",
                "#928374", "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b", "#8ec07c", "#ebdbb2",
            ],
            // gruvbox.vim's s:gb, dark, medium contrast
            &[
                ("bg", "#282828"),             // dark0 (bg0)
                ("bgAlt", "#1d2021"),          // dark0_hard
                ("surface", "#3c3836"),        // dark1 (bg1)
                ("overlay", "#504945"),        // dark2 (bg2)
                ("text", "#ebdbb2"),           // light1 (fg1)
                ("subtext", "#a89984"),        // light4 (fg4)
                ("muted", "#928374"),          // gray_245
                ("accent", "#83a598"),         // bright_blue
                ("statusWorking", "#83a598"),  // bright_blue
                ("statusNeedsYou", "#fe8019"), // bright_orange
                ("statusIdle", "#b8bb26"),     // bright_green
                ("statusBackground", "#8ec07c"), // bright_aqua
                ("danger", "#fb4934"),         // bright_red
                ("warn", "#fabd2f"),           // bright_yellow
                ("merged", "#d3869b"),         // bright_purple
                ("onNeedsYou", "#1d2021"),     // dark0_hard, by contrast
            ],
            // bright blue, green, yellow, red, purple, aqua, orange; neutral_blue
            ["#83a598", "#b8bb26", "#fabd2f", "#fb4934", "#d3869b", "#8ec07c", "#fe8019", "#458588"],
        );
    }

    #[test]
    fn nord_is_upstreams() {
        assert_named_theme(
            "nord",
            // nordtheme/xresources src/nord: nord0, nord4, cursor nord4; the
            // selection nord2
            ["#2e3440", "#d8dee9", "#d8dee9", "#434c5e"],
            [
                "#3b4252", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#88c0d0", "#e5e9f0",
                "#4c566a", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#8fbcbb", "#eceff4",
            ],
            // nordtheme/nord src/nord.css, nord0 to nord15
            &[
                ("bg", "#2e3440"),             // nord0
                ("bgAlt", "#252a33"),          // nord0 mixed 0.2 toward black: Nord has nothing darker
                ("surface", "#3b4252"),        // nord1
                ("overlay", "#434c5e"),        // nord2
                ("text", "#eceff4"),           // nord6
                ("subtext", "#d8dee9"),        // nord4
                ("muted", "#7a818c"),          // nord4 mixed 0.55 toward nord0: nord3 reads at 1.7:1
                ("accent", "#88c0d0"),         // nord8
                ("statusWorking", "#88c0d0"),  // nord8
                ("statusNeedsYou", "#d08770"), // nord12
                ("statusIdle", "#a3be8c"),     // nord14
                ("statusBackground", "#88c0d0"), // nord8
                ("danger", "#bf616a"),         // nord11
                ("warn", "#ebcb8b"),           // nord13
                ("merged", "#b48ead"),         // nord15
                ("onNeedsYou", "#252a33"),     // bg-alt, by contrast
            ],
            // nord9, nord14, nord13, nord11, nord15, nord8, nord12, nord10
            ["#81a1c1", "#a3be8c", "#ebcb8b", "#bf616a", "#b48ead", "#88c0d0", "#d08770", "#5e81ac"],
        );
    }

    #[test]
    fn explicit_values_beat_devaslife() {
        let resolved = resolve(
            &serde_json::from_str(
                r##"{ "themeSource": "devaslife", "fontFamily": "Iosevka", "fontSize": 15,
                     "colors": { "background": "#000000" } }"##,
            )
            .unwrap(),
        );
        assert_eq!(resolved.font_family, "Iosevka");
        assert_eq!(resolved.font_size, 15.0);
        assert_eq!(resolved.colors.background, "#000000");
        // What was not overridden is still the theme's.
        assert_eq!(resolved.colors.foreground, "#839496");
    }

    #[test]
    fn color_normalization() {
        assert_eq!(normalize_color("1e1e2e"), Some("#1e1e2e".into()));
        assert_eq!(normalize_color("#AABBCC"), Some("#aabbcc".into()));
        assert_eq!(normalize_color("red"), None);
    }
}
