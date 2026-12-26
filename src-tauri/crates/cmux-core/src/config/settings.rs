//! The mirador.json keys as a list a person can read and edit: each key's
//! group, kind, default and description, the values a file sets them to,
//! and the one function that writes a key back.

use std::ffi::OsStr;
use std::path::Path;

use cmux_protocol::{ChoiceOption, SettingKind, SettingRow, Shop, ShopInfo};
use serde_json::{json, Value};

use super::zoom::{FONT_SIZE_MAX, FONT_SIZE_MIN, UI_SCALE_MAX, UI_SCALE_MIN};
use super::{config_path, default_font_family, Computer, Config, FOCUS_RAIL_WIDTH, SIDEBAR_WIDTH, SIDEBAR_WIDTH_DEFAULT};
use crate::pty::conpty;

/// One mirador.json key, as the Settings pane describes it.
pub struct Setting {
    pub key: &'static str,
    pub group: &'static str,
    pub kind: SettingKind,
    pub default: String,
    pub description: &'static str,
}

fn option(value: Value) -> ChoiceOption {
    ChoiceOption { value, available: true, note: None }
}

fn choice(values: &[&str]) -> SettingKind {
    SettingKind::Choice { options: values.iter().map(|v| option(json!(v))).collect() }
}

fn setting(key: &'static str, group: &'static str, kind: SettingKind, default: &str, description: &'static str) -> Setting {
    Setting { key, group, kind, default: default.into(), description }
}

/// A width in whole pixels within `range`. The kind allows a fraction in
/// range; [`accepts`] refuses it, since [`Config`] reads a `u32`.
fn pixels(range: &std::ops::RangeInclusive<u32>) -> SettingKind {
    SettingKind::Number { min: f64::from(*range.start()), max: f64::from(*range.end()) }
}

/// What themeSource takes: the sources, then every named theme, so a
/// theme added to the table is a choice without touching this list.
fn theme_sources() -> Vec<&'static str> {
    let mut sources = vec!["auto", "ghostty", "wezterm", "builtin", "none"];
    sources.extend(super::NAMED_THEMES.iter().map(|t| t.name));
    sources
}

/// conpty's options as the pane offers them. [`settings`] gives auto and
/// system; a folder anywhere is taken too ([`accepts`]). Only here, for the
/// pane, is PATH (`path`) looked at: [`settings`] runs on every config
/// write, a zoom step or a sidebar drop included, and one PATH folder on a
/// drive that does not answer would hold each of them up. On Windows the
/// pane offers each folder on PATH that holds a conpty.dll, the ConPTYs
/// this machine already has, and says what auto loads here and which
/// folders hold a ConPTY that works (a conpty.dll without the
/// OpenConsole.exe it starts does not). The file's own folder, when it is
/// not one of those, shows as itself.
fn conpty_view_options(mut options: Vec<ChoiceOption>, value: Option<&Value>, path: Option<&OsStr>) -> Vec<ChoiceOption> {
    let on_path = match path {
        Some(path) if cfg!(windows) => conpty::on_path(path),
        _ => Vec::new(),
    };
    let first_on_path = on_path.first().map(|dir| dir.to_string_lossy().into_owned());
    options.extend(on_path.iter().map(|dir| option(json!(dir.to_string_lossy()))));
    if let Some(v) = value.and_then(Value::as_str) {
        let named = matches!(conpty::parse(Some(v)), Ok(conpty::Conpty::Auto | conpty::Conpty::System));
        if !named && !options.iter().any(|o| o.value == *v) {
            options.push(option(json!(v)));
        }
    }
    if !cfg!(windows) {
        return options;
    }
    options
        .into_iter()
        .map(|o| {
            let (available, note) = match o.value.as_str() {
                Some("auto") => match &first_on_path {
                    Some(dir) => (true, Some(format!("Loads the conpty.dll in {dir}"))),
                    None => (true, Some("No conpty.dll on PATH: Windows' own".to_string())),
                },
                Some("system") => (true, Some("Windows' own ConPTY".to_string())),
                Some(dir) => match conpty::folder_problem(Path::new(dir)) {
                    None => (true, None),
                    Some(problem) => (false, Some(problem.to_string())),
                },
                None => (true, None),
            };
            ChoiceOption { available, note, ..o }
        })
        .collect()
}

/// Every key of [`Config`], in the order the Settings pane shows them.
pub fn settings() -> Vec<Setting> {
    use SettingKind::{Bool, Number, ReadOnly, Slider, Text};
    let shell = if cfg!(windows) { "PowerShell 7, Windows PowerShell or cmd.exe" } else { "$SHELL" };
    vec![
        setting("themeSource", "Appearance", choice(&theme_sources()), "auto",
            "Where colors come from: auto uses Ghostty's config when there is one; builtin (or none) is Mirador's own colors."),
        setting("weztermScheme", "Appearance", Text, "none",
            "The wezterm scheme a wezterm theme source reads: a name in ~/.config/wezterm/colors, or a .toml path."),
        setting("fontFamily", "Appearance", Text, default_font_family(), "The terminal font, as a CSS font list."),
        setting("fontSize", "Appearance", Number { min: f64::from(FONT_SIZE_MIN), max: f64::from(FONT_SIZE_MAX) }, "13",
            "The terminal font size, in points. Zooming the terminals (View: Zoom Terminals In / Out, or Ctrl + wheel over one) sets it; resetting their zoom clears it."),
        setting("uiScale", "Appearance", Slider { min: UI_SCALE_MIN, max: UI_SCALE_MAX, step: 0.05, low: "Small".into(), high: "Large".into() }, "1",
            "The size of the whole window (sidebar, panes, terminals), as a browser's page zoom: 1 is the standard size. Zooming the terminals still works on top of it."),
        setting("colors", "Appearance", ReadOnly, "the theme's",
            "Colors that override the theme's: background, foreground, cursor, selection, palette."),
        setting("sidebarWidth", "Appearance", pixels(&SIDEBAR_WIDTH), &SIDEBAR_WIDTH_DEFAULT.to_string(),
            "The sidebar's width, in pixels. Dragging its edge sets it; a double-click on the edge clears it."),
        setting("sidebarGpu", "Appearance", Bool, "true",
            "Show this computer's GPUs in the sidebar's Usage section, under the accounts. Hidden, they are not read."),
        setting("scrollback", "Terminal", Number { min: 0.0, max: u32::MAX as f64 }, "10000", "Lines each terminal keeps above the screen."),
        setting("macOptionIsMeta", "Terminal", Bool, "false",
            "macOS only: Option+key sends Meta instead of typing its character, which non-US layouts need for [ ] { } |."),
        setting("shell", "Terminal", Text, shell, "The program panes run."),
        setting("shellArgs", "Terminal", ReadOnly, "none", "Arguments for a custom shell; when set, Mirador adds none of its own."),
        setting("defaultCwd", "Terminal", Text, "home directory",
            "Where a new tab's first pane starts; splits inherit their pane's directory."),
        setting("persistSessions", "Terminal", Bool, "true",
            "Keep terminals running when Mirador quits, and reattach to them next launch. Applies to new panes."),
        setting("allowSystemFolder", "Terminal", Bool, "false",
            "Windows only: let panes start in the Windows folder (C:\\Windows) or System32. Off, a pane saved there starts in defaultCwd or your home folder instead, and Mirador leaves that folder when it starts."),
        setting("conpty", "Terminal", choice(&["auto", "system"]), "auto",
            "Windows only: the ConPTY panes run under. auto loads the first conpty.dll Windows finds, one on PATH included; system is Windows' own; or a folder with conpty.dll and OpenConsole.exe. Applies to new panes; with persistSessions off, after a restart."),
        setting("agentsPerTab", "Agents", SettingKind::Choice { options: vec![option(json!(4)), option(json!(6)), option(json!(9))] }, "4",
            "How many agents a page of the wall's Grid layout holds."),
        setting("focusRailPosition", "Agents", choice(&["right", "top", "bottom"]), "right",
            "Where Focus shows the wall's other agents and tools: a column on the right, tabs in the header of the one shown large, or a row of tabs under it."),
        setting("focusRailWidth", "Agents", pixels(&FOCUS_RAIL_WIDTH), "a third of the wall",
            "The width of Focus's column beside the agent shown large, in pixels. Dragging its edge sets it; a double-click on the edge clears it."),
        setting("agentMessageColor", "Agents", Text, super::AGENT_MESSAGE_COLOR,
            "The color of messages agents send each other with mira agent send, in an agent's pane: a CSS hex color (#8b5cf6), or none to leave them as the agent draws them."),
        setting("teamCostWarnUsd", "Agents", Number { min: f64::MIN_POSITIVE, max: f64::MAX }, "0.5",
            "What starting a team may cost, in US dollars, before its weight in the editor warns."),
        setting("agentClick", "Agents", choice(&["wall", "pane"]), "wall",
            "What clicking an agent in the sidebar does: its tab's wall, or the agent alone."),
        setting("agentRoles", "Agents", ReadOnly, "none",
            "Named ways to start a Claude Code agent, each with its own model and system prompt."),
        setting("computers", "Agents", ReadOnly, "none",
            "Computers agents can work on over SSH: a name, an ssh host and the directory there. Added, changed and removed in the Computers pane or with mira computer."),
        setting("shops", "Agents", ReadOnly, "none",
            "Team shops to browse and install teams from, after the official one: a name and a git URL. Added and removed with mira shop."),
        setting("claudeAccounts", "Agents", ReadOnly, "none",
            "Claude Code accounts whose usage always shows, each a name and its config directory (what CLAUDE_CONFIG_DIR names): [{ \"name\": \"Work\", \"configDir\": \"~/.claude-work\" }]. An account an agent runs on shows without one."),
        setting("editorOpensIn", "Panes", choice(&["tab", "split"]), "tab", "Where the roles, ways and teams editor opens."),
        setting("diffOpensIn", "Panes", choice(&["tab", "split"]), "split", "Where a diff opens."),
        setting("graphOpensIn", "Panes", choice(&["tab", "split"]), "split", "Where the commit graph opens."),
        setting("markdownClick", "Panes", choice(&["reveal", "view"]), "reveal",
            "What a click on a Markdown file a terminal prints does: reveal shows it in Finder or Explorer, view opens it in a Markdown pane."),
        setting("markdownOpensIn", "Panes", choice(&["tab", "split"]), "split",
            "Where a Markdown file clicked in a terminal opens, when markdownClick is view."),
        setting("fileTreeIcons", "Panes", Bool, "true", "Show an icon for its type on each row of a file tree."),
        setting("externalEditor", "Panes", Text, crate::external_editor::DEFAULT,
            "The editor a pane's Open in Editor opens its directory in: a command on your PATH, with arguments if it needs them (subl -n). The directory goes last."),
        setting("keybindings", "Advanced", ReadOnly, "the built-in bindings",
            "Accelerators mapped to actions; \"none\" removes a built-in one."),
        setting("customCommands", "Advanced", ReadOnly, "none", "Commands of your own in the palette."),
    ]
}

/// Whether `value` is one `setting` takes: its kind allows it, and
/// [`Config`] reads it, so writing it can never stop the file parsing
/// (a fraction in `scrollback` is a number in range, and not a `u32`).
fn accepts(setting: &Setting, value: &Value) -> bool {
    let kind_allows = match &setting.kind {
        // Only what conpty::parse takes: auto, system, or a folder holding a
        // ConPTY, wherever it is. Not by being offered: a folder on PATH is
        // offered for its conpty.dll alone, and may lack the OpenConsole.exe.
        SettingKind::Choice { .. } if setting.key == "conpty" => {
            value.as_str().is_some_and(|v| conpty::parse(Some(v)).is_ok())
        }
        SettingKind::Choice { options } => options.iter().any(|o| o.value == *value),
        SettingKind::Bool => value.is_boolean(),
        SettingKind::Number { min, max } | SettingKind::Slider { min, max, .. } => {
            value.as_f64().is_some_and(|n| n >= *min && n <= *max)
        }
        SettingKind::Text => value.is_string(),
        SettingKind::ReadOnly => true,
    };
    kind_allows && serde_json::from_value::<Config>(json!({ setting.key: value })).is_ok()
}

/// Reads the file at `path` as JSON; a missing file is an empty object.
fn read_object(path: &Path) -> Result<serde_json::Map<String, Value>, String> {
    let value = match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<Value>(&text).map_err(|e| format!("mirador.json: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(format!("mirador.json: {e}")),
    };
    match value {
        Value::Object(obj) => Ok(obj),
        _ => Err("mirador.json is not a JSON object".into()),
    }
}

/// Every setting with the value mirador.json gives it.
pub fn settings_view() -> Result<Vec<SettingRow>, String> {
    settings_view_in(&config_path(), &super::ghostty::user_config_path(), super::wezterm::colors_dir().as_deref())
}

/// Every setting with the value the file at `path` gives it, and whether
/// that value is valid. A file that does not parse is that error, not a
/// view of the defaults, which would show as if nothing were set.
/// `ghostty` is where a Ghostty config would be and `wezterm_colors` where
/// wezterm schemes are by name, for themeSource's notes. On Windows the
/// folders on PATH are looked at too, for conpty's ([`conpty_view_options`]):
/// a PATH folder on a drive that does not answer slows this view, never a
/// write. Nothing else on disk is looked at.
fn settings_view_in(path: &Path, ghostty: &Path, wezterm_colors: Option<&Path>) -> Result<Vec<SettingRow>, String> {
    let obj = read_object(path)?;
    Ok(settings()
        .into_iter()
        // Where a Markdown file opens means nothing while a click reveals
        // it, so the pane shows that row only once the click views it. The
        // view alone: the key is still accepted and written whatever
        // markdownClick says, by the CLI as by the file.
        .filter(|s| s.key != "markdownOpensIn" || obj.get("markdownClick") == Some(&json!("view")))
        .map(|s| {
            let value = obj.get(s.key).cloned();
            let kind = match s.kind.clone() {
                SettingKind::Choice { options } if s.key == "themeSource" => {
                    SettingKind::Choice { options: theme_options(options, &obj, ghostty, wezterm_colors) }
                }
                SettingKind::Choice { options } if s.key == "conpty" => {
                    SettingKind::Choice {
                        options: conpty_view_options(options, value.as_ref(), std::env::var_os("PATH").as_deref()),
                    }
                }
                kind => kind,
            };
            SettingRow {
                set: obj.contains_key(s.key),
                valid: value.as_ref().is_none_or(|v| accepts(&s, v)),
                key: s.key.into(),
                label: label(s.key),
                group: s.group.into(),
                kind,
                default: s.default,
                description: s.description.into(),
                value,
            }
        })
        .collect())
}

/// `key` as words a person reads: "fontSize" is "Font size".
fn label(key: &str) -> String {
    let mut words = String::new();
    for c in key.chars() {
        if c.is_uppercase() && !words.is_empty() {
            words.push(' ');
        }
        words.extend(c.to_lowercase());
    }
    // An initialism stays one: "UI scale", not "Ui scale".
    if let Some(rest) = words.strip_prefix("ui ") {
        return format!("UI {rest}");
    }
    let mut chars = words.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// Whether `row` is one a search for `query` finds: every word of it is in
/// the key, the label, the description or the group, whatever the case. A
/// blank query finds every row. Words, not a fuzzy subsequence: a long
/// description holds the letters of almost anything in order. The pane
/// and the palette both find settings with it, so one found in one is
/// found in the other.
pub fn matches(row: &SettingRow, query: &str) -> bool {
    let haystack = [&row.key, &row.label, &row.description, &row.group].map(|s| s.to_lowercase());
    query.split_whitespace().all(|word| {
        let word = word.to_lowercase();
        haystack.iter().any(|field| field.contains(&word))
    })
}

/// themeSource's options as the pane offers them, from the file and the
/// disk: whether a source has anything to read, and what auto does here.
/// "none" is accepted, an alias of builtin that older files use, but not
/// offered: a file that has it still shows it, set and valid.
fn theme_options(
    options: Vec<ChoiceOption>,
    obj: &serde_json::Map<String, Value>,
    ghostty: &Path,
    wezterm_colors: Option<&Path>,
) -> Vec<ChoiceOption> {
    let has_ghostty = ghostty.exists();
    let scheme = obj.get("weztermScheme").and_then(Value::as_str).filter(|s| !s.trim().is_empty());
    options
        .into_iter()
        .filter(|o| o.value != "none")
        .map(|o| {
            let (available, note) = match o.value.as_str() {
                Some("auto") if has_ghostty => (true, Some("Uses your Ghostty config".to_string())),
                Some("auto") => (true, Some("No Ghostty config: builtin colors".to_string())),
                Some("ghostty") if !has_ghostty => (false, Some(format!("No Ghostty config at {}", ghostty.display()))),
                Some("wezterm") => match scheme {
                    None => (false, Some("Set weztermScheme first".to_string())),
                    Some(name)
                        if super::wezterm::scheme_path(name, wezterm_colors)
                            .and_then(|p| super::wezterm::import_from(&p))
                            .is_none() =>
                    {
                        (false, Some(format!("No wezterm scheme {name}")))
                    }
                    Some(_) => (true, None),
                },
                _ => (true, None),
            };
            ChoiceOption { available, note, ..o }
        })
        .collect()
}

/// Sets `key` in mirador.json, or removes it with `None`.
pub fn set_config_value(key: &str, value: Option<Value>) -> Result<(), String> {
    set_config_value_in(&config_path(), key, value)
}

/// Sets `key` to `value` in the file at `path`, creating it if absent, or
/// removes the key with `None`. Only that key changes: the file is edited
/// as JSON, not read into [`Config`] and written back, which would drop
/// keys Config does not know and every value it reads loosely. Unknown
/// and read-only keys and values the key does not take are refused, and
/// a file that does not parse is left alone, not replaced.
pub(super) fn set_config_value_in(path: &Path, key: &str, value: Option<Value>) -> Result<(), String> {
    let setting = settings()
        .into_iter()
        .find(|s| s.key == key)
        .ok_or_else(|| format!("mirador.json has no setting {key}"))?;
    if setting.kind == SettingKind::ReadOnly {
        return Err(format!("{key} is edited in mirador.json itself"));
    }
    if let Some(v) = &value {
        if !accepts(&setting, v) {
            return Err(format!("{key} does not take {v}"));
        }
    }
    let mut obj = read_object(path)?;
    // Nothing to change, nothing written: a reset of a key the file does
    // not hold (a double-click on an edge never dragged) or a value it
    // already has would only reformat the person's file.
    if obj.get(key) == value.as_ref() {
        return Ok(());
    }
    match value {
        Some(v) => {
            obj.insert(key.into(), v);
        }
        None => {
            obj.shift_remove(key);
        }
    }
    write_object(path, obj)
}

/// Sets `key` in mirador.json to what `text` reads as, or removes it when
/// `text` is blank.
pub fn set_config_text(key: &str, text: &str) -> Result<(), String> {
    set_config_text_in(&config_path(), key, text)
}

/// Sets `key` in the file at `path` to the value `text` reads as for the
/// key's kind, through [`set_config_value_in`], so a value out of range or
/// not offered is refused as it refuses it. Blank text removes the key: the
/// default is back. A number is read as one (a whole one as an integer,
/// which a `u32` key reads), a bool as true or false, a choice as the
/// option written as `text` (so "6" is agentsPerTab's number 6), and text
/// as it is.
pub(super) fn set_config_text_in(path: &Path, key: &str, text: &str) -> Result<(), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return set_config_value_in(path, key, None);
    }
    let kind = settings().into_iter().find(|s| s.key == key).map(|s| s.kind);
    let value = match kind {
        Some(SettingKind::Number { .. } | SettingKind::Slider { .. }) => {
            let number = trimmed
                .parse::<i64>()
                .map(Value::from)
                .ok()
                .or_else(|| trimmed.parse::<f64>().ok().and_then(serde_json::Number::from_f64).map(Value::Number));
            number.ok_or_else(|| format!("{key} takes a number, not {trimmed}"))?
        }
        Some(SettingKind::Bool) => match trimmed {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => return Err(format!("{key} takes true or false, not {trimmed}")),
        },
        Some(SettingKind::Choice { options }) => options
            .into_iter()
            .map(|o| o.value)
            .find(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string) == trimmed)
            .unwrap_or_else(|| json!(trimmed)),
        // Text as typed; an unknown or read-only key is refused below.
        _ => json!(text),
    };
    set_config_value_in(path, key, Some(value))
}

fn write_object(path: &Path, obj: serde_json::Map<String, Value>) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(&Value::Object(obj)).map_err(|e| e.to_string())?;
    std::fs::write(path, text + "\n").map_err(|e| e.to_string())
}

/// Adds a computer to mirador.json's `computers`.
pub fn add_computer(name: &str, host: &str, dir: &str) -> Result<Computer, String> {
    add_computer_in(&config_path(), name, host, dir)
}

/// Changes the computer `original` in mirador.json's `computers`.
pub fn update_computer(original: &str, name: &str, host: &str, dir: &str) -> Result<Computer, String> {
    update_computer_in(&config_path(), original, name, host, dir)
}

/// Removes the computer `name` from mirador.json's `computers`.
pub fn remove_computer(name: &str) -> Result<(), String> {
    remove_computer_in(&config_path(), name)
}

/// Appends a computer to `computers` in the file at `path`, as
/// [`set_config_value_in`] edits a key: as JSON, so nothing else in the
/// file changes. `computers` is read-only in the Settings pane, since it
/// takes no single value, so this, [`update_computer_in`] and
/// [`remove_computer_in`] are the ways the app writes it.
pub(super) fn add_computer_in(path: &Path, name: &str, host: &str, dir: &str) -> Result<Computer, String> {
    let computer = checked_computer(name, host, dir)?;
    let mut obj = read_object(path)?;
    let mut list = computer_list(&obj)?;
    unclaimed(&list, &computer.name)?;
    list.push(serde_json::to_value(&computer).map_err(|e| e.to_string())?);
    obj.insert("computers".into(), Value::Array(list));
    write_object(path, obj)?;
    Ok(computer)
}

/// Replaces the computer `original` in the file at `path` where it is,
/// as [`add_computer_in`] writes: the other computers in their order,
/// nothing else changed, not even a key of the entry `Computer` does not
/// know. It may keep its name or take one no other computer has. The
/// entry changed is the one `computers_in` lists; a later entry of the
/// same name, which only a hand edit makes, is left alone. A change that
/// changes nothing writes nothing, as [`set_config_value_in`].
pub(super) fn update_computer_in(path: &Path, original: &str, name: &str, host: &str, dir: &str) -> Result<Computer, String> {
    let computer = checked_computer(name, host, dir)?;
    let mut obj = read_object(path)?;
    let mut list = computer_list(&obj)?;
    let at = listed_at(&list, original)?;
    if computer.name != original.trim() {
        unclaimed(&list, &computer.name)?;
    }
    let before = list[at].clone();
    for (key, value) in [("name", &computer.name), ("host", &computer.host), ("dir", &computer.dir)] {
        list[at][key] = json!(value);
    }
    if list[at] == before {
        return Ok(computer);
    }
    obj.insert("computers".into(), Value::Array(list));
    write_object(path, obj)?;
    Ok(computer)
}

/// Removes the computer `name` from the file at `path`, as
/// [`update_computer_in`] finds it. A later entry of the same name is left
/// alone, and is the one `computers_in` lists from then on.
pub(super) fn remove_computer_in(path: &Path, name: &str) -> Result<(), String> {
    let mut obj = read_object(path)?;
    let mut list = computer_list(&obj)?;
    let at = listed_at(&list, name)?;
    list.remove(at);
    obj.insert("computers".into(), Value::Array(list));
    write_object(path, obj)
}

/// Fetches the shop at `url` and adds it to mirador.json's `shops`,
/// under the name its `shop.json` gives: answers that `shop.json` and how
/// many teams its index lists. A shop whose index does not parse is
/// refused here, not when someone browses it.
pub fn add_shop(url: &str) -> Result<(ShopInfo, usize), String> {
    let url = url.trim();
    crate::shop::check_url(url)?;
    // Before the network: a URL already listed needs no fetch to refuse.
    let (config, _) = super::load();
    if let Some(s) = super::shops_in(&config).into_iter().find(|s| s.url == url) {
        return Err(format!("`{url}` is already the shop `{}`", s.name));
    }
    let fetched = crate::shop::fetch(url)?;
    let read = |file: &str| {
        std::fs::read_to_string(fetched.dir.join(file)).map_err(|e| format!("{file}: {e}: not a team shop"))
    };
    let added = (|| {
        let info = crate::shop::parse_shop(&read("shop.json")?)?;
        let teams = crate::shop::parse_index(&read("index.json")?)?.len();
        add_shop_in(&config_path(), &info.name, url)?;
        Ok((info, teams))
    })();
    // A shop refused is not kept in the cache either.
    if added.is_err() {
        let _ = crate::shop::forget(url);
    }
    added
}

/// Removes the shop `name` from mirador.json's `shops`, and its files
/// from the app's cache.
pub fn remove_shop(name: &str) -> Result<(), String> {
    let removed = remove_shop_in(&config_path(), name)?;
    crate::shop::forget(&removed.url)
}

/// Appends a shop to `shops` in the file at `path`, as
/// [`add_computer_in`] adds a computer. No two listed shops share a name
/// or a URL, the official one included.
pub(super) fn add_shop_in(path: &Path, name: &str, url: &str) -> Result<Shop, String> {
    let shop = Shop { name: name.trim().into(), url: url.trim().into() };
    if !crate::roles::is_name(&shop.name) {
        return Err(format!("`{}` can't name a shop: letters, digits, `-`, `_` and `.`, not starting with `-` or `.`", shop.name));
    }
    crate::shop::check_url(&shop.url)?;
    let mut obj = read_object(path)?;
    let mut list = shop_list(&obj)?;
    let config: Config = serde_json::from_value(json!({ "shops": list })).map_err(|e| e.to_string())?;
    for listed in super::shops_in(&config) {
        if listed.name == shop.name {
            return Err(format!("there is already a shop `{}`", shop.name));
        }
        if listed.url == shop.url {
            return Err(format!("`{}` is already the shop `{}`", shop.url, listed.name));
        }
    }
    list.push(serde_json::to_value(&shop).map_err(|e| e.to_string())?);
    obj.insert("shops".into(), Value::Array(list));
    write_object(path, obj)?;
    Ok(shop)
}

/// Removes the shop `name` from the file at `path`: the entry
/// `shops_in` lists as it. The official shop is not in the file and
/// cannot be removed.
pub(super) fn remove_shop_in(path: &Path, name: &str) -> Result<Shop, String> {
    let name = name.trim();
    if name == crate::shop::OFFICIAL_NAME {
        return Err(format!("`{name}` is the official shop: it is always listed"));
    }
    let mut obj = read_object(path)?;
    let mut list = shop_list(&obj)?;
    let config: Config = serde_json::from_value(json!({ "shops": list })).map_err(|e| e.to_string())?;
    let unknown = || format!("there is no shop `{name}`");
    let listed = super::shops_in(&config).into_iter().find(|s| s.name == name).ok_or_else(unknown)?;
    let trimmed = |s: &Shop| Shop { name: s.name.trim().into(), url: s.url.trim().into() };
    let at = config.shops.iter().position(|s| trimmed(s) == listed).ok_or_else(unknown)?;
    list.remove(at);
    obj.insert("shops".into(), Value::Array(list));
    write_object(path, obj)?;
    Ok(listed)
}

/// `shops` in `obj`, to be edited, refused as [`computer_list`] refuses.
fn shop_list(obj: &serde_json::Map<String, Value>) -> Result<Vec<Value>, String> {
    let list = match obj.get("shops") {
        None => Vec::new(),
        Some(Value::Array(list)) => list.clone(),
        Some(_) => return Err("shops in mirador.json is not a list".into()),
    };
    if serde_json::from_value::<Config>(json!({ "shops": list })).is_err() {
        return Err("shops in mirador.json has an entry that is not a shop".into());
    }
    Ok(list)
}

/// A computer as it is saved: trimmed. The name goes on command lines and
/// in palette entries, so it is a role's kind of name (`roles::is_name`).
fn checked_computer(name: &str, host: &str, dir: &str) -> Result<Computer, String> {
    let computer = Computer { name: name.trim().into(), host: host.trim().into(), dir: dir.trim().into() };
    if !crate::roles::is_name(&computer.name) {
        return Err(format!(
            "`{}` can't name a computer: letters, digits, `-`, `_` and `.`, not starting with `-` or `.`",
            computer.name
        ));
    }
    if computer.host.is_empty() {
        return Err("a computer needs an ssh host".into());
    }
    if computer.dir.is_empty() {
        return Err("a computer needs the directory where the work is".into());
    }
    Ok(computer)
}

/// `computers` in `obj`, to be edited. One that is not a list of computers
/// is refused, not repaired: as set_config_value_in, the app never writes
/// what Config cannot read back.
fn computer_list(obj: &serde_json::Map<String, Value>) -> Result<Vec<Value>, String> {
    let list = match obj.get("computers") {
        None => Vec::new(),
        Some(Value::Array(list)) => list.clone(),
        Some(_) => return Err("computers in mirador.json is not a list".into()),
    };
    if serde_json::from_value::<Config>(json!({ "computers": list })).is_err() {
        return Err("computers in mirador.json has an entry that is not a computer".into());
    }
    Ok(list)
}

/// Refuses `name` when an entry in `list` has it: no two computers share
/// a name.
fn unclaimed(list: &[Value], name: &str) -> Result<(), String> {
    if list.iter().any(|c| c["name"].as_str().map(str::trim) == Some(name)) {
        return Err(format!("there is already a computer `{name}`"));
    }
    Ok(())
}

/// Where in `list`, a [`computer_list`], the computer `computers_in` lists
/// as `name` is.
fn listed_at(list: &[Value], name: &str) -> Result<usize, String> {
    let name = name.trim();
    let config: Config = serde_json::from_value(json!({ "computers": list })).map_err(|e| e.to_string())?;
    let unknown = || format!("there is no computer `{name}`");
    let listed = super::computers_in(&config).into_iter().find(|c| c.name == name).ok_or_else(unknown)?;
    // The first entry that trims to it: an earlier one would have been
    // usable too, and listed instead.
    let trimmed = |c: &Computer| Computer { name: c.name.trim().into(), host: c.host.trim().into(), dir: c.dir.trim().into() };
    config.computers.iter().position(|c| trimmed(c) == listed).ok_or_else(unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("mirador-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("mirador").join("mirador.json")
    }

    fn read(path: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn a_computer_is_added_and_nothing_else_changes() {
        let path = temp_config("computers");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"fontSize": 14, "someFutureKey": {"kept": true}}"#).unwrap();
        let added = add_computer_in(&path, " box ", "devbox", "~/work/app").unwrap();
        assert_eq!(added, Computer { name: "box".into(), host: "devbox".into(), dir: "~/work/app".into() });
        add_computer_in(&path, "gpu", "-p 2222 me@gpu.example", "/srv/app").unwrap();
        let file = read(&path);
        assert_eq!(file["fontSize"], 14);
        assert_eq!(file["someFutureKey"], json!({ "kept": true }), "a key Config does not know survives");
        assert_eq!(
            file["computers"],
            json!([
                { "name": "box", "host": "devbox", "dir": "~/work/app" },
                { "name": "gpu", "host": "-p 2222 me@gpu.example", "dir": "/srv/app" },
            ])
        );
        let config: Config = serde_json::from_value(file).unwrap();
        assert_eq!(config.computers.len(), 2);
    }

    #[test]
    fn a_computer_needs_a_new_shell_safe_name_a_host_and_a_dir() {
        let path = temp_config("computers-bad");
        add_computer_in(&path, "box", "devbox", "~/work").unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let dup = add_computer_in(&path, "box", "other", "~/x").unwrap_err();
        assert_eq!(dup, "there is already a computer `box`");
        for bad in ["", "my box", "-box", ".box", "box;rm", "bo$x"] {
            let err = add_computer_in(&path, bad, "devbox", "~/work").unwrap_err();
            assert!(err.contains("can't name a computer"), "{bad}: {err}");
        }
        assert!(add_computer_in(&path, "b2", " ", "~/work").unwrap_err().contains("ssh host"));
        assert!(add_computer_in(&path, "b2", "devbox", "").unwrap_err().contains("directory"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "a refused computer changes nothing");

        std::fs::write(&path, r#"{"computers": ["nope"]}"#).unwrap();
        assert!(add_computer_in(&path, "b2", "devbox", "~/w").unwrap_err().contains("not a computer"));
        std::fs::write(&path, r#"{"computers": "nope"}"#).unwrap();
        assert!(add_computer_in(&path, "b2", "devbox", "~/w").unwrap_err().contains("not a list"));
        // The Settings pane does not write it: it takes no single value.
        assert!(set_config_value_in(&path, "computers", Some(json!([]))).is_err());
    }

    /// Three computers and keys of other kinds, as a file to change.
    fn three_computers(name: &str) -> std::path::PathBuf {
        let path = temp_config(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"fontSize": 14, "someFutureKey": {"kept": true}}"#).unwrap();
        for (name, host) in [("a", "ha"), ("box", "devbox"), ("c", "hc")] {
            add_computer_in(&path, name, host, "/w").unwrap();
        }
        path
    }

    #[test]
    fn a_computer_is_changed_in_its_place_and_nothing_else_changes() {
        let path = three_computers("computers-update");
        let changed = update_computer_in(&path, " box ", "box", " other ", " ~/x ").unwrap();
        assert_eq!(changed, Computer { name: "box".into(), host: "other".into(), dir: "~/x".into() });
        update_computer_in(&path, "c", "lab", "hc", "/w").unwrap();
        let file = read(&path);
        assert_eq!(file["computers"][1]["host"], "other");
        assert_eq!(file["fontSize"], 14);
        assert_eq!(file["someFutureKey"], json!({ "kept": true }));
        assert_eq!(
            file["computers"],
            json!([
                { "name": "a", "host": "ha", "dir": "/w" },
                { "name": "box", "host": "other", "dir": "~/x" },
                { "name": "lab", "host": "hc", "dir": "/w" },
            ])
        );
    }

    /// An entry keeps what the app does not know of it, and a change to
    /// what it already is does not rewrite the file.
    #[test]
    fn a_change_keeps_the_rest_of_its_entry_and_none_writes_nothing() {
        let path = temp_config("computers-update-keep");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = r#"{"computers":[{"name":"box","host":"devbox","dir":"/w","someFutureField":1}]}"#;
        std::fs::write(&path, text).unwrap();
        update_computer_in(&path, "box", "box", "devbox", " /w ").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "nothing changed, nothing written");
        update_computer_in(&path, "box", "box", "other", "/w").unwrap();
        assert_eq!(read(&path)["computers"], json!([{ "name": "box", "host": "other", "dir": "/w", "someFutureField": 1 }]));
    }

    #[test]
    fn a_change_is_refused_with_the_file_unchanged() {
        let path = three_computers("computers-update-bad");
        let before = std::fs::read_to_string(&path).unwrap();
        assert_eq!(update_computer_in(&path, "box", "c", "devbox", "/w").unwrap_err(), "there is already a computer `c`");
        assert_eq!(update_computer_in(&path, "nope", "nope", "h", "/w").unwrap_err(), "there is no computer `nope`");
        assert!(update_computer_in(&path, "box", "my box", "devbox", "/w").unwrap_err().contains("can't name a computer"));
        assert!(update_computer_in(&path, "box", "box", " ", "/w").unwrap_err().contains("ssh host"));
        assert!(update_computer_in(&path, "box", "box", "devbox", "").unwrap_err().contains("directory"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "a refused change writes nothing");

        for (text, says) in [(r#"{"computers": ["nope"]}"#, "not a computer"), (r#"{"computers": "nope"}"#, "not a list")] {
            std::fs::write(&path, text).unwrap();
            assert!(update_computer_in(&path, "box", "box", "h", "/w").unwrap_err().contains(says), "{text}");
            assert!(remove_computer_in(&path, "box").unwrap_err().contains(says), "{text}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "not repaired");
        }
    }

    #[test]
    fn a_computer_is_removed_and_nothing_else_changes() {
        let path = three_computers("computers-remove");
        remove_computer_in(&path, " box ").unwrap();
        let file = read(&path);
        assert_eq!((&file["fontSize"], &file["someFutureKey"]), (&json!(14), &json!({ "kept": true })));
        assert_eq!(
            file["computers"],
            json!([{ "name": "a", "host": "ha", "dir": "/w" }, { "name": "c", "host": "hc", "dir": "/w" }])
        );
        let before = std::fs::read_to_string(&path).unwrap();
        assert_eq!(remove_computer_in(&path, "box").unwrap_err(), "there is no computer `box`");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    /// A hand edit can repeat a name or leave an entry unusable. A change
    /// or a removal goes to the entry the app lists, the first usable one
    /// of that name; the others stay as they are.
    #[test]
    fn a_change_goes_to_the_listed_entry_of_a_repeated_name() {
        let path = temp_config("computers-repeated");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let unusable = json!({ "name": "box", "host": "nodir" });
        let later = json!({ "name": "box", "host": "h2", "dir": "/two" });
        let file = json!({ "computers": [unusable, { "name": " box ", "host": "h1", "dir": "/one" }, later] });
        std::fs::write(&path, file.to_string()).unwrap();

        update_computer_in(&path, "box", "box", "h1", "/changed").unwrap();
        assert_eq!(read(&path)["computers"], json!([unusable, { "name": "box", "host": "h1", "dir": "/changed" }, later]));
        remove_computer_in(&path, "box").unwrap();
        assert_eq!(read(&path)["computers"], json!([unusable, later]));
        let config: Config = serde_json::from_value(read(&path)).unwrap();
        assert_eq!(super::super::computers_in(&config)[0].host, "h2", "the later one is listed now");
    }

    #[test]
    fn a_shop_is_added_and_removed_and_nothing_else_changes() {
        let path = temp_config("shops");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"fontSize": 14, "someFutureKey": {"kept": true}}"#).unwrap();
        let added = add_shop_in(&path, " acme ", "git@git.acme.example:teams/shop.git").unwrap();
        assert_eq!(added, Shop { name: "acme".into(), url: "git@git.acme.example:teams/shop.git".into() });
        add_shop_in(&path, "mine", "https://git.example.com/me/teams").unwrap();
        let file = read(&path);
        assert_eq!((&file["fontSize"], &file["someFutureKey"]), (&json!(14), &json!({ "kept": true })));
        assert_eq!(
            file["shops"],
            json!([
                { "name": "acme", "url": "git@git.acme.example:teams/shop.git" },
                { "name": "mine", "url": "https://git.example.com/me/teams" }
            ])
        );
        assert_eq!(remove_shop_in(&path, " acme ").unwrap().url, "git@git.acme.example:teams/shop.git");
        assert_eq!(read(&path)["shops"], json!([{ "name": "mine", "url": "https://git.example.com/me/teams" }]));
        let before = std::fs::read_to_string(&path).unwrap();
        assert_eq!(remove_shop_in(&path, "acme").unwrap_err(), "there is no shop `acme`");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    /// No two shops share a name or a URL, the official one included,
    /// and it cannot be removed. A refusal writes nothing.
    #[test]
    fn a_shop_is_refused_when_listed_bad_or_official() {
        let path = temp_config("shops-refused");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"shops": [{ "name": "acme", "url": "https://git.acme.example/shop" }]}"#).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        for (name, url, says) in [
            ("acme", "https://other.example/shop", "there is already a shop `acme`"),
            ("other", "https://git.acme.example/shop", "is already the shop `acme`"),
            ("mirador-teams", "https://fork.example/teams", "there is already a shop `mirador-teams`"),
            ("copy", "https://github.com/SuperHomer/mirador-teams", "is already the shop `mirador-teams`"),
            ("my shop", "https://x.example/shop", "can't name a shop"),
            ("local", "/srv/shop.git", "a local path is not a shop"),
        ] {
            let err = add_shop_in(&path, name, url).unwrap_err();
            assert!(err.contains(says), "{name} {url}: {err}");
        }
        assert_eq!(remove_shop_in(&path, "mirador-teams").unwrap_err(), "`mirador-teams` is the official shop: it is always listed");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn every_config_key_has_a_setting() {
        // Config serializes every field, unset ones as null, so a field
        // added without a setting shows here.
        let config = serde_json::to_value(Config::default()).unwrap();
        let mut fields: Vec<&str> = config.as_object().unwrap().keys().map(String::as_str).collect();
        let mut keys: Vec<&str> = settings().iter().map(|s| s.key).collect();
        fields.sort();
        keys.sort();
        assert_eq!(fields, keys);
    }

    /// A double-click on an edge never dragged resets a width the file does
    /// not hold: the person's file is left byte for byte, not reformatted.
    #[test]
    fn a_change_that_changes_nothing_leaves_the_file_alone() {
        let path = temp_config("noop");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mine = "{\"fontSize\":14,\n  \"shell\" : \"pwsh\"}";
        std::fs::write(&path, mine).unwrap();

        set_config_value_in(&path, "sidebarWidth", None).unwrap();
        set_config_value_in(&path, "fontSize", Some(json!(14))).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), mine);

        // Removing a key the file has still writes.
        set_config_value_in(&path, "fontSize", None).unwrap();
        assert_eq!(read(&path), json!({ "shell": "pwsh" }));
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn setting_a_key_keeps_every_other_key_in_its_place() {
        let path = temp_config("keep");
        // No file yet: it is made, with the one key.
        set_config_value_in(&path, "fontSize", Some(json!(14))).unwrap();
        assert_eq!(read(&path), json!({ "fontSize": 14 }));

        std::fs::write(&path, r#"{ "zeta": 1, "fontSize": 15, "themeSource": "auto", "somethingNew": { "a": [1, 2] } }"#).unwrap();
        set_config_value_in(&path, "fontSize", Some(json!(12.5))).unwrap();
        set_config_value_in(&path, "persistSessions", Some(json!(false))).unwrap();
        // No cap on scrollback beyond what a u32 holds.
        set_config_value_in(&path, "scrollback", Some(json!(2_000_000))).unwrap();
        let cfg = read(&path);
        let keys: Vec<&String> = cfg.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["zeta", "fontSize", "themeSource", "somethingNew", "persistSessions", "scrollback"]);
        assert_eq!(cfg["fontSize"], 12.5);
        assert_eq!(cfg["somethingNew"], json!({ "a": [1, 2] }));

        // None removes the key, and the others keep their order.
        set_config_value_in(&path, "fontSize", None).unwrap();
        let cfg = read(&path);
        let keys: Vec<&String> = cfg.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["zeta", "themeSource", "somethingNew", "persistSessions", "scrollback"]);
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn values_a_key_does_not_take_are_refused_and_the_file_left_alone() {
        let path = temp_config("refuse");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = r#"{ "fontSize": 13 }"#;
        std::fs::write(&path, text).unwrap();
        for (key, value) in [
            ("themeSource", json!("solarized")), // not a choice
            ("scrollback", json!(u64::from(u32::MAX) + 1)),
            ("agentsPerTab", json!(5)),
            ("focusRailPosition", json!("left")), // not a choice
            ("focusRailPosition", json!("off")),
            ("focusRailPosition", json!(true)),
            ("agentsPerTab", json!("6")), // a choice of numbers
            ("fontSize", json!(200)),     // out of range
            ("fontSize", json!(73)),
            ("scrollback", json!(1.5)),   // in range, but not a whole number
            ("persistSessions", json!("yes")), // wrong type
            ("shell", json!(7)),
            ("keybindings", json!({})), // read-only
            ("noSuchKey", json!(1)),    // unknown
        ] {
            assert!(set_config_value_in(&path, key, Some(value.clone())).is_err(), "{key} = {value}");
        }
        assert!(set_config_value_in(&path, "colors", None).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);

        // A file that does not parse is not replaced.
        std::fs::write(&path, "{ broken").unwrap();
        assert!(set_config_value_in(&path, "fontSize", Some(json!(14))).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ broken");
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn the_rail_position_takes_its_three_choices() {
        // What the wall's Rail control writes.
        let path = temp_config("rail");
        for position in ["top", "bottom", "right"] {
            set_config_value_in(&path, "focusRailPosition", Some(json!(position))).unwrap();
            assert_eq!(read(&path), json!({ "focusRailPosition": position }));
        }
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn widths_take_whole_pixels_in_their_range() {
        let path = temp_config("widths");
        // What a drag writes, and the Settings pane.
        set_config_value_in(&path, "sidebarWidth", Some(json!(300))).unwrap();
        set_config_value_in(&path, "focusRailWidth", Some(json!(520))).unwrap();
        assert_eq!(read(&path), json!({ "sidebarWidth": 300, "focusRailWidth": 520 }));
        for (key, value) in [
            ("sidebarWidth", json!(159)),
            ("sidebarWidth", json!(601)),
            ("sidebarWidth", json!(300.5)), // in range, but no u32
            ("focusRailWidth", json!(149)),
            ("focusRailWidth", json!(1601)),
            ("focusRailWidth", json!("wide")),
        ] {
            assert!(set_config_value_in(&path, key, Some(value.clone())).is_err(), "{key} = {value}");
        }
        assert_eq!(read(&path), json!({ "sidebarWidth": 300, "focusRailWidth": 520 }));
        // A double-click on the edge: the key goes, the default is back.
        set_config_value_in(&path, "focusRailWidth", None).unwrap();
        assert_eq!(read(&path), json!({ "sidebarWidth": 300 }));
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn the_view_shows_what_the_file_sets_and_whether_it_is_valid() {
        let path = temp_config("view");
        // No file: every setting but where a viewed Markdown file opens,
        // none set.
        let rows = settings_view_in(&path, &no_ghostty(&path), Some(&wezterm_colors(&path))).unwrap();
        assert_eq!(rows.len(), settings().len() - 1);
        assert!(rows.iter().all(|r| r.value.is_none() && r.valid));

        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{ "agentsPerTab": 5, "fontSize": 14, "keybindings": { "mod+t": "new_tab" } }"#).unwrap();
        let rows = settings_view_in(&path, &no_ghostty(&path), Some(&wezterm_colors(&path))).unwrap();
        let row = |key: &str| rows.iter().find(|r| r.key == key).unwrap();
        assert_eq!((row("agentsPerTab").value.clone(), row("agentsPerTab").valid), (Some(json!(5)), false));
        assert_eq!((row("fontSize").value.clone(), row("fontSize").valid), (Some(json!(14)), true));
        assert!(row("keybindings").valid);
        assert_eq!(row("themeSource").value, None);

        // A file that does not parse is an error, not the defaults.
        std::fs::write(&path, "{ broken").unwrap();
        assert!(settings_view_in(&path, &no_ghostty(&path), Some(&wezterm_colors(&path))).is_err());
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn ui_scale_is_a_slider_from_small_to_large_and_shows_a_value_out_of_it_invalid() {
        let path = temp_config("slider");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{ "uiScale": 2 }"#).unwrap();
        let rows = settings_view_in(&path, &no_ghostty(&path), Some(&wezterm_colors(&path))).unwrap();
        let row = rows.iter().find(|r| r.key == "uiScale").unwrap();
        assert_eq!(
            row.kind,
            SettingKind::Slider { min: 0.75, max: 1.5, step: 0.05, low: "Small".into(), high: "Large".into() }
        );
        assert_eq!((row.value.clone(), row.set, row.valid), (Some(json!(2)), true, false));
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn where_a_markdown_file_opens_shows_only_once_a_click_views_it() {
        let path = temp_config("markdown");
        let shown = |path: &Path| {
            let rows = settings_view_in(path, &no_ghostty(path), Some(&wezterm_colors(path))).unwrap();
            assert!(rows.iter().any(|r| r.key == "markdownClick"));
            rows.iter().any(|r| r.key == "markdownOpensIn")
        };
        assert!(!shown(&path), "no file: a click reveals");

        // Written with markdownClick unset: accepted, and still not shown.
        set_config_value_in(&path, "markdownOpensIn", Some(json!("tab"))).unwrap();
        assert_eq!(read(&path), json!({ "markdownOpensIn": "tab" }));
        assert!(!shown(&path));

        set_config_value_in(&path, "markdownClick", Some(json!("reveal"))).unwrap();
        assert!(!shown(&path));
        set_config_value_in(&path, "markdownClick", Some(json!("view"))).unwrap();
        assert!(shown(&path));
        set_config_value_in(&path, "markdownClick", None).unwrap();
        assert!(!shown(&path));

        // Nor is a bad markdownClick a view.
        set_config_value_in(&path, "markdownOpensIn", None).unwrap();
        std::fs::write(&path, r#"{ "markdownClick": "View" }"#).unwrap();
        assert!(!shown(&path));
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_key_set_to_null_is_set_invalid_and_removable() {
        let path = temp_config("null");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{ "fontSize": null, "zeta": 1 }"#).unwrap();
        let rows = settings_view_in(&path, &no_ghostty(&path), Some(&wezterm_colors(&path))).unwrap();
        let row = rows.iter().find(|r| r.key == "fontSize").unwrap();
        assert!(row.set, "the key is in the file");
        assert!(!row.valid, "null is not a size");
        assert!(!rows.iter().find(|r| r.key == "scrollback").unwrap().set);

        set_config_value_in(&path, "fontSize", None).unwrap();
        assert_eq!(read(&path), json!({ "zeta": 1 }));
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_label_is_the_key_as_words() {
        assert_eq!(label("fontSize"), "Font size");
        assert_eq!(label("macOptionIsMeta"), "Mac option is meta");
        assert_eq!(label("teamCostWarnUsd"), "Team cost warn usd");
        assert_eq!(label("shell"), "Shell");
        assert_eq!(label("uiScale"), "UI scale");
    }

    /// The keys a search finds, in the pane's order.
    fn found(query: &str) -> Vec<String> {
        let path = temp_config("search");
        let rows = settings_view_in(&path, &no_ghostty(&path), Some(&wezterm_colors(&path))).unwrap();
        rows.into_iter().filter(|r| matches(r, query)).map(|r| r.key).collect()
    }

    #[test]
    fn a_search_finds_a_setting_by_key_label_description_or_group() {
        assert_eq!(found("fontsize"), ["fontSize"], "the key, whatever the case");
        assert_eq!(found("Font size"), ["fontSize"], "the label's words");
        assert!(found("ConPTY").contains(&"conpty".to_string()), "a word of the description");
        let agents = found("agents");
        for s in settings().iter().filter(|s| s.group == "Agents") {
            assert!(agents.contains(&s.key.to_string()), "the group finds {}", s.key);
        }
        assert_eq!(found("sidebar width"), ["sidebarWidth"], "every word, not any");
        assert!(found("sidebar nothing-like-this").is_empty());
        assert!(found("zzzz").is_empty());
        // Every row the view shows: all but markdownOpensIn, with nothing set.
        assert_eq!(found("").len(), settings().len() - 1, "a blank query finds every row");
        assert_eq!(found("  \t ").len(), settings().len() - 1);
    }

    #[test]
    fn a_search_finds_a_setting_of_every_kind() {
        for (query, key) in [
            ("rail position", "focusRailPosition"), // choice
            ("option meta", "macOptionIsMeta"),     // bool
            ("scrollback", "scrollback"),           // number
            ("external editor", "externalEditor"),  // text
            ("keybindings", "keybindings"),         // read-only
        ] {
            assert!(found(query).contains(&key.to_string()), "{query} finds {key}");
        }
    }

    #[test]
    fn typed_text_is_written_as_its_kind_or_refused_with_why() {
        let path = temp_config("text");
        for (key, text, written) in [
            ("focusRailPosition", "top", json!("top")),
            ("agentsPerTab", " 6 ", json!(6)), // a choice of numbers
            ("persistSessions", "false", json!(false)),
            ("fontSize", "14", json!(14)),
            ("teamCostWarnUsd", "1.25", json!(1.25)),
            ("uiScale", "1.25", json!(1.25)), // a slider, typed
            ("externalEditor", "subl -n", json!("subl -n")),
        ] {
            set_config_text_in(&path, key, text).unwrap();
            assert_eq!(read(&path)[key], written, "{key} = {text:?}");
        }
        let before = std::fs::read_to_string(&path).unwrap();
        for (key, text, says) in [
            ("focusRailPosition", "left", "focusRailPosition does not take \"left\""),
            ("agentsPerTab", "5", "agentsPerTab does not take \"5\""),
            ("persistSessions", "yes", "persistSessions takes true or false, not yes"),
            ("fontSize", "abc", "fontSize takes a number, not abc"),
            ("uiScale", "big", "uiScale takes a number, not big"),
            ("uiScale", "2", "uiScale does not take 2"),
            ("fontSize", "200", "fontSize does not take 200"),
            ("scrollback", "1.5", "scrollback does not take 1.5"),
            ("keybindings", "{}", "keybindings is edited in mirador.json itself"),
            ("noSuchKey", "1", "mirador.json has no setting noSuchKey"),
        ] {
            assert_eq!(set_config_text_in(&path, key, text).unwrap_err(), says, "{key} = {text:?}");
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "a refused value changes nothing");

        for key in ["focusRailPosition", "agentsPerTab", "persistSessions", "fontSize", "uiScale", "externalEditor"] {
            set_config_text_in(&path, key, "  ").unwrap();
            assert!(read(&path).get(key).is_none(), "blank text removes {key}");
        }
        assert_eq!(read(&path), json!({ "teamCostWarnUsd": 1.25 }));
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    /// Where no Ghostty config is, beside the test's mirador.json.
    fn no_ghostty(path: &Path) -> std::path::PathBuf {
        path.parent().unwrap().join("no-ghostty").join("config")
    }

    /// Where wezterm schemes by name are for the test, beside its
    /// mirador.json: never the real home's.
    fn wezterm_colors(path: &Path) -> std::path::PathBuf {
        path.parent().unwrap().join("wezterm-colors")
    }

    /// themeSource's options as the view gives them: value → (available, note).
    fn theme_choices(path: &Path, ghostty: &Path) -> Vec<(String, bool, Option<String>)> {
        let rows = settings_view_in(path, ghostty, Some(&wezterm_colors(path))).unwrap();
        let row = rows.into_iter().find(|r| r.key == "themeSource").unwrap();
        let SettingKind::Choice { options } = row.kind else { panic!("themeSource is a choice") };
        options.into_iter().map(|o| (o.value.as_str().unwrap().to_string(), o.available, o.note)).collect()
    }

    fn choice_of(choices: &[(String, bool, Option<String>)], value: &str) -> (bool, Option<String>) {
        let (_, available, note) = choices.iter().find(|(v, _, _)| v == value).unwrap_or_else(|| panic!("{value} offered"));
        (*available, note.clone())
    }

    #[test]
    fn theme_sources_say_whether_they_can_do_anything() {
        let path = temp_config("sources");
        let dir = path.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "{}").unwrap();

        // No Ghostty config, no weztermScheme.
        let ghostty = no_ghostty(&path);
        let c = theme_choices(&path, &ghostty);
        assert_eq!(choice_of(&c, "auto"), (true, Some("No Ghostty config: builtin colors".into())));
        assert_eq!(choice_of(&c, "ghostty"), (false, Some(format!("No Ghostty config at {}", ghostty.display()))));
        assert_eq!(choice_of(&c, "wezterm"), (false, Some("Set weztermScheme first".into())));
        assert_eq!(choice_of(&c, "builtin"), (true, None));
        assert_eq!(choice_of(&c, "devaslife"), (true, None));
        // "none" is an alias kept for old files, offered nowhere.
        assert!(c.iter().all(|(v, _, _)| v != "none"));

        // A Ghostty config there: auto uses it, ghostty is available.
        let ghostty = dir.join("ghostty").join("config");
        std::fs::create_dir_all(ghostty.parent().unwrap()).unwrap();
        std::fs::write(&ghostty, "background = 101010\n").unwrap();
        let c = theme_choices(&path, &ghostty);
        assert_eq!(choice_of(&c, "auto"), (true, Some("Uses your Ghostty config".into())));
        assert_eq!(choice_of(&c, "ghostty"), (true, None));

        // A weztermScheme that resolves to nothing, then one that does.
        let missing = dir.join("missing.toml");
        std::fs::write(&path, json!({ "weztermScheme": missing.to_str().unwrap() }).to_string()).unwrap();
        let c = theme_choices(&path, &ghostty);
        assert_eq!(choice_of(&c, "wezterm"), (false, Some(format!("No wezterm scheme {}", missing.display()))));
        let scheme = dir.join("light.toml");
        std::fs::write(&scheme, "[colors]\nbackground = \"#fdf6e3\"\nforeground = \"#657b83\"\n").unwrap();
        std::fs::write(&path, json!({ "weztermScheme": scheme.to_str().unwrap() }).to_string()).unwrap();
        assert_eq!(choice_of(&theme_choices(&path, &ghostty), "wezterm"), (true, None));

        // A scheme by name is looked for in the colors directory passed in,
        // and only there.
        std::fs::write(&path, json!({ "weztermScheme": "Light" }).to_string()).unwrap();
        assert_eq!(choice_of(&theme_choices(&path, &ghostty), "wezterm"), (false, Some("No wezterm scheme Light".into())));
        let colors = wezterm_colors(&path);
        std::fs::create_dir_all(&colors).unwrap();
        std::fs::copy(&scheme, colors.join("Light.toml")).unwrap();
        assert_eq!(choice_of(&theme_choices(&path, &ghostty), "wezterm"), (true, None));

        // Other choices carry no notes, but conpty's, which has its own test.
        let rows = settings_view_in(&path, &ghostty, Some(&wezterm_colors(&path))).unwrap();
        for row in rows.iter().filter(|r| r.key != "themeSource" && r.key != "conpty") {
            if let SettingKind::Choice { options } = &row.kind {
                assert!(options.iter().all(|o| o.available && o.note.is_none()), "{}", row.key);
            }
        }
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn a_hidden_or_unavailable_theme_source_is_still_valid_and_written() {
        let path = temp_config("hidden");
        let dir = path.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();
        // A file with the hidden alias shows it, set and valid.
        std::fs::write(&path, r#"{ "themeSource": "none" }"#).unwrap();
        let rows = settings_view_in(&path, &no_ghostty(&path), Some(&wezterm_colors(&path))).unwrap();
        let row = rows.iter().find(|r| r.key == "themeSource").unwrap();
        assert!(row.set && row.valid);
        // An unavailable one is written all the same: the file may be
        // shared with a machine where it does something.
        set_config_value_in(&path, "themeSource", Some(json!("ghostty"))).unwrap();
        set_config_value_in(&path, "themeSource", Some(json!("wezterm"))).unwrap();
        set_config_value_in(&path, "themeSource", Some(json!("none"))).unwrap();
        assert_eq!(read(&path), json!({ "themeSource": "none" }));
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    /// The probe the test below runs in a process of its own, with a PATH
    /// it chose: prints the conpty options of the list every config write
    /// goes through. Run alone, without the variable, it does nothing.
    #[test]
    #[ignore = "run in a process of its own by writing_a_setting_does_not_look_at_path"]
    fn probe_conpty_options_of_a_write() {
        if std::env::var_os("MIRADOR_SETTINGS_PROBE").is_none() {
            return;
        }
        let row = settings().into_iter().find(|s| s.key == "conpty").unwrap();
        let SettingKind::Choice { options } = row.kind else { panic!("conpty is a choice") };
        println!("\noptions: {}", json!(options.into_iter().map(|o| o.value).collect::<Vec<_>>()));
    }

    /// What every config write goes through offers conpty auto and system
    /// only: it does not look at PATH, where one folder on a drive that does
    /// not answer would hold up each write. The pane's view does. Checked in
    /// a process whose PATH is one folder holding a conpty.dll, so the
    /// result does not depend on this machine's PATH.
    #[test]
    fn writing_a_setting_does_not_look_at_path() {
        let dir = std::env::temp_dir().join(format!("mirador-settings-write-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(conpty::DLL), b"").unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "config::settings::tests::probe_conpty_options_of_a_write", "--ignored", "--nocapture", "--test-threads=1"])
            .env("MIRADOR_SETTINGS_PROBE", "1")
            .env("PATH", std::env::join_paths([&dir]).unwrap())
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let options = stdout.lines().find_map(|l| l.strip_prefix("options: ")).unwrap_or_else(|| panic!("no probe line: {stdout}"));
        assert_eq!(serde_json::from_str::<Value>(options).unwrap(), json!(["auto", "system"]), "{stdout}");
    }

    /// A folder on PATH is offered, in the pane, for its conpty.dll alone.
    /// Offered is not taken: without its OpenConsole.exe it is refused, and
    /// shown so.
    #[test]
    fn an_offered_conpty_folder_without_its_host_is_refused_all_the_same() {
        let dir = std::env::temp_dir().join(format!("mirador-settings-offered-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(conpty::DLL), b"").unwrap();
        let named = json!(dir.to_str().unwrap());
        let setting = settings().into_iter().find(|s| s.key == "conpty").unwrap();
        assert!(!accepts(&setting, &named), "a folder without OpenConsole.exe is taken for being offered");
        if cfg!(windows) {
            let SettingKind::Choice { options } = setting.kind.clone() else { unreachable!() };
            let path = std::env::join_paths([&dir]).unwrap();
            let shown = conpty_view_options(options, None, Some(&path));
            let offered = shown.iter().find(|o| o.value == named).expect("a folder on PATH with a conpty.dll is offered");
            assert!(!offered.available);
            assert_eq!(offered.note.as_deref(), Some("no OpenConsole.exe beside its conpty.dll"));
            let auto = shown.iter().find(|o| o.value == "auto").unwrap();
            assert_eq!(auto.note, Some(format!("Loads the conpty.dll in {}", dir.display())));
        }
        std::fs::write(dir.join(conpty::HOST), b"").unwrap();
        assert!(accepts(&setting, &named), "with both files it is a ConPTY");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn conpty_takes_auto_system_or_a_folder_with_a_conpty_in_it() {
        let path = temp_config("conpty");
        let dir = path.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "{}").unwrap();
        let row = |path: &Path| {
            let rows = settings_view_in(path, &no_ghostty(path), Some(&wezterm_colors(path))).unwrap();
            rows.into_iter().find(|r| r.key == "conpty").unwrap()
        };
        let options = |row: &SettingRow| match &row.kind {
            SettingKind::Choice { options } => options.clone(),
            other => panic!("conpty is a choice, not {other:?}"),
        };

        // A folder with a ConPTY in it, on no PATH: auto, system and it are taken.
        let folder = dir.join("openconsole");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(conpty::DLL), b"").unwrap();
        std::fs::write(folder.join(conpty::HOST), b"").unwrap();
        let named = json!(folder.to_str().unwrap());
        for value in [json!("auto"), json!("system"), named.clone()] {
            set_config_value_in(&path, "conpty", Some(value.clone())).unwrap();
            assert_eq!(read(&path)["conpty"], value);
        }
        // The file's folder shows as itself, set, valid and available.
        let shown = row(&path);
        assert!(shown.set && shown.valid);
        let own = options(&shown).into_iter().find(|o| o.value == named).expect("the file's folder is offered");
        assert!(own.available);
        assert!(options(&shown).iter().any(|o| o.value == "auto") && options(&shown).iter().any(|o| o.value == "system"));

        // Without the OpenConsole.exe it starts, the folder is no ConPTY:
        // refused, and so are a bare name and a number.
        std::fs::remove_file(folder.join(conpty::HOST)).unwrap();
        for value in [named.clone(), json!("WezTerm"), json!(1)] {
            assert!(set_config_value_in(&path, "conpty", Some(value.clone())).is_err(), "{value}");
        }
        assert_eq!(read(&path)["conpty"], named, "the file is left alone");
        // A file that still names it shows it invalid, and on Windows why.
        let shown = row(&path);
        assert!(shown.set && !shown.valid);
        if cfg!(windows) {
            let own = options(&shown).into_iter().find(|o| o.value == named).unwrap();
            assert!(!own.available);
            assert_eq!(own.note.as_deref(), Some("no OpenConsole.exe beside its conpty.dll"));
        }
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }
}
