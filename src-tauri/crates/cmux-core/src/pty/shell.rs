//! Which program a pane runs, and how a command string is handed to it.
//!
//! Panes are interactive shells; command panes (`mira run`, the 🤖 chip)
//! hand one command line to the same shell non-interactively. Both honor
//! the `shell` / `shellArgs` config keys, so anything from `nu` to Git
//! Bash works — the platform defaults just pick something sane:
//! the login `$SHELL` on unix, PowerShell 7 → Windows PowerShell → `cmd`
//! on Windows.

use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;
#[cfg(unix)]
use std::sync::{Mutex, OnceLock};
#[cfg(unix)]
use std::time::{Duration, Instant};

use portable_pty::CommandBuilder;

/// How a shell wants a one-off command line handed to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `sh`, `bash`, `zsh`, `fish`, … — POSIX `-lc <cmd>`.
    Posix,
    /// `pwsh` / `powershell` — `-Command <cmd>`.
    PowerShell,
    /// `cmd.exe` — `/C <cmd>`.
    Cmd,
}

impl Kind {
    fn of(program: &str) -> Kind {
        match stem(program).as_str() {
            "pwsh" | "powershell" => Kind::PowerShell,
            "cmd" => Kind::Cmd,
            // Unknown shells are assumed POSIX-ish: `-c` is near-universal.
            _ => Kind::Posix,
        }
    }
}

/// The program's name, lowercased, without its directory or extension.
fn stem(program: &str) -> String {
    // Windows paths are backslash-separated whichever host parses them
    // (this also runs in tests on macOS), so normalize before splitting.
    let program = program.replace('\\', "/");
    Path::new(&program)
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// The configured shell (`shell` + `shellArgs` in mirador.json), if any.
/// Read per spawn so an edited config applies to the next pane.
fn configured() -> Option<(String, Vec<String>)> {
    let (cfg, _) = crate::config::load();
    let shell = cfg.shell?;
    if shell.trim().is_empty() {
        return None;
    }
    Some((shell, cfg.shell_args.unwrap_or_default()))
}

#[cfg(not(windows))]
fn platform_default() -> String {
    std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into())
}

/// PowerShell 7 if it is installed, else the Windows PowerShell that ships
/// with the OS, else `cmd.exe` (which always exists).
#[cfg(windows)]
fn platform_default() -> String {
    if let Some(pwsh) = find_program("pwsh.exe") {
        return pwsh.to_string_lossy().into_owned();
    }
    let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let windows_powershell = PathBuf::from(&system_root)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    if windows_powershell.exists() {
        return windows_powershell.to_string_lossy().into_owned();
    }
    std::env::var("ComSpec").unwrap_or_else(|_| format!(r"{system_root}\System32\cmd.exe"))
}

/// Looks `exe` up on PATH, plus the default PowerShell 7 install location
/// (a fresh `winget install` does not refresh an already-running Mirador's
/// environment).
#[cfg(windows)]
fn find_program(exe: &str) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join(exe);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let program_files = std::env::var("ProgramFiles").ok()?;
    let candidate = PathBuf::from(program_files).join(r"PowerShell\7").join(exe);
    candidate.is_file().then_some(candidate)
}

/// The shell process with its environment and cwd set, plus how to talk to
/// it and whether the user configured it themselves.
fn base(cwd: Option<&str>) -> (CommandBuilder, Kind, bool) {
    let user_configured = configured();
    let configured_by_user = user_configured.is_some();
    let (program, extra) = user_configured.unwrap_or_else(|| (platform_default(), Vec::new()));
    let kind = Kind::of(&program);
    let mut cmd = CommandBuilder::new(&program);
    for arg in extra {
        cmd.arg(arg);
    }
    // Harmless on Windows, and picked up by anything MSYS/Cygwin-based.
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    match cwd {
        Some(dir) if Path::new(dir).is_dir() => cmd.cwd(dir),
        _ => {
            if let Some(home) = crate::config::home_dir() {
                cmd.cwd(home);
            }
        }
    }
    (cmd, kind, configured_by_user)
}

/// The interactive shell for a new pane.
pub fn interactive(cwd: Option<&str>) -> CommandBuilder {
    let (mut cmd, kind, configured_by_user) = base(cwd);
    // A configured shell gets its configured arguments and nothing else —
    // second-guessing a user's `shellArgs` only breaks things.
    if configured_by_user {
        return cmd;
    }
    match kind {
        Kind::Posix => {
            // Login shell so the user's profile (PATH, prompt) loads.
            cmd.arg("-l");
            #[cfg(unix)]
            integrate_zsh(&mut cmd, &crate::config::config_dir().join("zsh"));
        }
        Kind::Cmd => {}
        Kind::PowerShell => {
            cmd.arg("-NoLogo");
            // Report the working directory on every prompt (OSC 7) — the
            // only reliable cwd source for PowerShell, whose `cd` does not
            // move the *process* working directory.
            if let Some(script) = shell_integration_script() {
                cmd.arg("-NoExit");
                cmd.arg("-Command");
                cmd.arg(format!(". {}", quote_for(Kind::PowerShell, &script)));
            }
        }
    }
    cmd
}

/// PATH as the user's *interactive* shell sees it, or `None` if it cannot be
/// had.
///
/// Launched from Finder, the app inherits launchd's PATH, not the user's. A
/// pane escapes that by being an interactive shell — it reads `.zshrc`, which
/// is where PATH usually grows (`~/.local/bin`, nvm, pyenv, conda). A command
/// pane cannot: making it interactive would hand the command its own process
/// group and break pane close. So ask the shell once, in a throwaway process,
/// and reuse the answer for the rest of the run.
///
/// `env` rather than echoing `$PATH`: it is the one spelling every shell
/// agrees on (fish's `$PATH` is a list, and prints space-separated).
#[cfg(unix)]
pub fn interactive_path() -> Option<&'static str> {
    shell_env().map(|env| env.path.as_str())
}

/// The shell's environment: remembered, or looked up now. One lookup runs
/// at a time: a caller arriving while one runs waits for its answer
/// rather than starting a second shell.
#[cfg(unix)]
fn shell_env() -> Option<&'static ShellEnv> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    if let Some(env) = SHELL_ENV.get() {
        return Some(env);
    }
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    cached(&SHELL_ENV, resolve_interactive_env)
}

/// What the interactive shell's environment says, from the one `env` run.
#[cfg(unix)]
static SHELL_ENV: OnceLock<ShellEnv> = OnceLock::new();

/// The part of an interactive shell's environment Mirador keeps.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(unix), allow(dead_code))]
struct ShellEnv {
    path: String,
    /// Whether `ANTHROPIC_API_KEY` is set, non-empty: only that, never
    /// its value. Every pane, and so every Claude Code started in one,
    /// gets it, though the app itself (launched from the Dock) does not.
    anthropic_key: bool,
}

/// Whether the panes' shell sets `ANTHROPIC_API_KEY`, from the same
/// lookup that finds their PATH. It never waits on the shell: without an
/// answer yet it says None at once and starts a lookup in the background,
/// so the next caller has one. Only reading what the startup lookup left
/// made one slow startup permanent (it missed its deadline, nothing asked
/// again, the key read as absent for the app's life); running the lookup
/// in the caller made a slow rc cost every usage read 5 s. None too for a
/// shell that is not POSIX. Windows has no such lookup (no `-ilc`):
/// there, None, and the caller goes by its own environment.
#[cfg(unix)]
pub fn interactive_anthropic_key() -> Option<bool> {
    if let Some(env) = SHELL_ENV.get() {
        return Some(env.anthropic_key);
    }
    look_up_in_background();
    None
}

/// After a lookup, how long before a background one may run again: a
/// hung rc file is not re-run on every poll.
#[cfg(unix)]
const RETRY_GAP: Duration = Duration::from_secs(60);

/// When a background lookup may start: none running, and none started
/// within the gap.
#[cfg(unix)]
struct Gate {
    in_flight: bool,
    last: Option<Instant>,
}

#[cfg(unix)]
impl Gate {
    /// Whether to start one at `now`, marking it started if so.
    fn begin(&mut self, now: Instant) -> bool {
        if self.in_flight || self.last.is_some_and(|t| now.saturating_duration_since(t) < RETRY_GAP) {
            return false;
        }
        self.in_flight = true;
        self.last = Some(now);
        true
    }
}

#[cfg(unix)]
static GATE: Mutex<Gate> = Mutex::new(Gate { in_flight: false, last: None });

/// Starts one lookup off the caller's thread, if the gate lets it.
#[cfg(unix)]
fn look_up_in_background() {
    if !GATE.lock().unwrap_or_else(|e| e.into_inner()).begin(Instant::now()) {
        return;
    }
    std::thread::spawn(|| {
        let _ = shell_env();
        GATE.lock().unwrap_or_else(|e| e.into_inner()).in_flight = false;
    });
}

#[cfg(not(unix))]
pub fn interactive_anthropic_key() -> Option<bool> {
    None
}

/// Memoizes a *successful* lookup only.
///
/// Caching the failure too is what made one slow moment permanent: the
/// lookup runs a whole interactive shell, so a machine busy restoring a
/// session can blow the deadline once — and every command pane for the
/// rest of the app's life then ran with launchd's PATH. The visible
/// symptom was a restored `claude --resume` pane dying with "command not
/// found", for a binary that pane's own shell finds fine. A failure is
/// now just a miss: the next command pane asks again.
#[cfg(unix)]
fn cached<T>(cache: &'static OnceLock<T>, resolve: impl FnOnce() -> Option<T>) -> Option<&'static T> {
    if let Some(found) = cache.get() {
        return Some(found);
    }
    let resolved = resolve()?;
    Some(cache.get_or_init(|| resolved))
}

/// Resolves the PATH ahead of the first command pane, off the main
/// thread. Asking at spawn time meant paying an interactive shell's
/// startup exactly when the app was busiest — during session restore,
/// which is also when a restored agent pane wants to rerun.
#[cfg(unix)]
pub fn warm_interactive_path() {
    look_up_in_background();
}

#[cfg(not(unix))]
pub fn warm_interactive_path() {}

#[cfg(unix)]
fn resolve_interactive_env() -> Option<ShellEnv> {
    use std::process::{Command, Stdio};
    let (shell, _) = configured().unwrap_or_else(|| (platform_default(), Vec::new()));
    if Kind::of(&shell) != Kind::Posix {
        return None;
    }
    let mut child = Command::new(&shell)
        .arg("-ilc")
        .arg("env")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    // A slow rc file (nvm, conda) must not hold a pane open forever, and a
    // hung one must not hold it forever at all.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                return None;
            }
            Err(_) => return None,
        }
    }
    let out = child.wait_with_output().ok()?;
    parse_env(&String::from_utf8_lossy(&out.stdout))
}

/// `env`'s output, read for the PATH (none, or an empty one, is no
/// answer) and for whether `ANTHROPIC_API_KEY` has a value. The key's
/// value is looked at only to see that it is not empty, and not kept.
#[cfg_attr(not(unix), allow(dead_code))]
fn parse_env(out: &str) -> Option<ShellEnv> {
    let mut path = None;
    let mut anthropic_key = false;
    for line in out.lines() {
        if let Some(p) = line.strip_prefix("PATH=") {
            path = Some(p.to_string());
        } else if let Some(key) = line.strip_prefix("ANTHROPIC_API_KEY=") {
            anthropic_key = !key.is_empty();
        }
    }
    Some(ShellEnv { path: path.filter(|p| !p.is_empty())?, anthropic_key })
}

/// The same shell, running one command line.
pub fn run_command(command: &str, cwd: Option<&str>) -> CommandBuilder {
    let (mut cmd, kind, _) = base(cwd);
    match kind {
        // Login but NOT interactive: `-i` would switch job control on, and a
        // shell in monitor mode puts the command in its own process group —
        // out of reach of the process-group signal that closing a pane sends,
        // so a dev server would outlive its pane. `interactive_path` is what
        // makes up for the .zshrc this therefore never reads.
        Kind::Posix => {
            #[cfg(unix)]
            if let Some(path) = interactive_path() {
                cmd.env("PATH", path);
            }
            cmd.arg("-lc");
            cmd.arg(command);
        }
        Kind::Cmd => {
            cmd.arg("/D");
            cmd.arg("/C");
            cmd.arg(command);
        }
        Kind::PowerShell => {
            cmd.arg("-NoLogo");
            cmd.arg("-NoProfile");
            cmd.arg("-Command");
            // PowerShell's own exit code does not track the last native
            // command's; forwarding $LASTEXITCODE is what makes
            // `mira run --wait` report the real exit code.
            cmd.arg(format!("{command}; exit $LASTEXITCODE"));
        }
    }
    cmd
}

/// Has a zsh read Mirador's `.zshenv`, written to `dir`, before the
/// person's own startup files: it loads `mira`'s completions at the first
/// prompt, then gets out of the way. Those files are not ours to edit, and
/// ZDOTDIR is the only hook zsh gives before them — the one Ghostty and
/// VS Code use too. The `.zshenv` restores ZDOTDIR first thing, from
/// MIRADOR_ZDOTDIR when the person had one. Any other shell, or a `dir`
/// that can't be written, is left as it was.
#[cfg(unix)]
fn integrate_zsh(cmd: &mut CommandBuilder, dir: &Path) {
    const SCRIPT: &str = include_str!("shell-integration.zsh");
    let is_zsh = cmd.get_argv().first().is_some_and(|program| stem(&program.to_string_lossy()) == "zsh");
    if !is_zsh || std::fs::create_dir_all(dir).and_then(|()| write_whole(&dir.join(".zshenv"), SCRIPT)).is_err() {
        return;
    }
    match cmd.get_env("ZDOTDIR").map(|theirs| theirs.to_owned()) {
        Some(theirs) => cmd.env("MIRADOR_ZDOTDIR", theirs),
        None => cmd.env_remove("MIRADOR_ZDOTDIR"),
    }
    cmd.env("ZDOTDIR", dir);
}

/// Writes `text` to `path` the way a shell starting meanwhile can read: a
/// whole file under another name, renamed over the old one. Each pane's
/// spawn rewrites its script, and an in-place write truncates it first: a
/// zsh starting a moment earlier — a restore, a team starting — read an
/// empty `.zshenv`, kept Mirador's ZDOTDIR and skipped the person's
/// `.zshrc`. The name is this process's and this write's own, as panes
/// spawn from several threads at once.
fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.{n}", std::process::id()));
    let temp = path.with_file_name(name);
    let written = std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// Writes (refreshing on every launch) the PowerShell prompt hook and
/// returns its path. `None` if it can't be written — the pane still opens,
/// it just won't report its cwd.
#[cfg(windows)]
fn shell_integration_script() -> Option<String> {
    const SCRIPT: &str = include_str!("shell-integration.ps1");
    let path = crate::config::config_dir().join("shell-integration.ps1");
    let _ = std::fs::create_dir_all(crate::config::config_dir());
    // Two spawns at once both rename onto this file, and Windows can refuse
    // the second rename (access denied) while the first one's file is in
    // place: that file is the same script, as good as ours.
    if write_whole(&path, SCRIPT).is_err() && !path.is_file() {
        return None;
    }
    Some(path.to_string_lossy().into_owned())
}

#[cfg(not(windows))]
fn shell_integration_script() -> Option<String> {
    None
}

/// Quotes one argument for a command line typed into a pane's interactive
/// shell — the shell [`interactive`] would start now — so it arrives as a
/// single word whatever it holds.
pub fn quote_arg(arg: &str) -> String {
    let program = configured()
        .map(|(shell, _)| shell)
        .unwrap_or_else(platform_default);
    quote_for_program(&program, arg)
}

/// `arg` as one word for `program`. fish is POSIX enough for
/// [`Kind::Posix`] in everything but this: inside single quotes it reads
/// `\'` and `\\` as escapes, so in POSIX's quoting a `\` before a `'`
/// would end the string somewhere else and run what follows. fish's own
/// way is those two escaped and nothing else.
fn quote_for_program(program: &str, arg: &str) -> String {
    if stem(program) == "fish" {
        return format!("'{}'", arg.replace('\\', r"\\").replace('\'', r"\'"));
    }
    quote_for(Kind::of(program), arg)
}

/// `path` quoted to be typed into a pane, as a dropped or sent file's is,
/// so that it reaches the shell as one literal word: a name is anyone's to
/// choose, and `report$(calc).png` in the double quotes PowerShell and Git
/// Bash expand would run `calc`. A `remote` (SSH) pane's path is typed
/// into the remote's shell, which is POSIX whatever runs here; a local
/// one's into the shell [`quote_arg`] quotes for. Refused when that shell
/// cannot take the path as typed text (see [`quote_path_for`]), or when a
/// shell started inside it might not.
pub fn quote_path(path: &str, remote: bool) -> Result<String, String> {
    if remote {
        // Refused as a local POSIX shell's would be: `pwsh` runs on a
        // remote as well.
        return quote_path_for("sh", path);
    }
    let program = configured()
        .map(|(shell, _)| shell)
        .unwrap_or_else(platform_default);
    quote_path_for(&program, path)
}

fn quote_path_for(program: &str, path: &str) -> Result<String, String> {
    // cmd expands `%VAR%` inside double quotes, and `!VAR!` under delayed
    // expansion, and has no plain escape for either there; a Windows name
    // cannot hold `"`, so the double quotes are otherwise enough.
    if Kind::of(program) == Kind::Cmd && path.contains(['%', '!']) {
        return Err(format!(
            "{path}: the configured shell, cmd, cannot take a path holding % or ! as typed text"
        ));
    }
    // The path is quoted for the shell the pane started with, but a person
    // may have started PowerShell inside it, which ends a single-quoted
    // string on any curly single quote as well: `'a’$(calc)’.png'`, quoted
    // for zsh, runs `calc` in a `pwsh` typed into that zsh. No quoting is
    // safe in both, so outside PowerShell such a name is not typed at all.
    if Kind::of(program) != Kind::PowerShell && path.contains(CURLY_SINGLE_QUOTES) {
        return Err(format!(
            "{path}: a path holding a curly single quote (\u{2018} \u{2019} \u{201A} \u{201B}) is not typed: \
             PowerShell, if started in the pane, would end the quoting there and run what follows"
        ));
    }
    // And the other way round: fish started inside a PowerShell pane reads
    // `\'` inside single quotes as an escaped quote, so in PowerShell's
    // doubled `'C:\x\''$(calc)''.png'` the string goes on past the quote
    // fish should have ended it on, and fish runs `$(calc)`. Refused on
    // every quote PowerShell doubles, though fish escapes only `'`. A path
    // ending in a backslash is the same case, the quote after it being the
    // closing one: `'C:\'` is unterminated to fish, and the next path's
    // quoting turns inside out. So a dropped drive root is refused too.
    if Kind::of(program) == Kind::PowerShell
        && (path.ends_with('\\')
            || path
                .chars()
                .zip(path.chars().skip(1))
                .any(|(a, b)| a == '\\' && (b == '\'' || CURLY_SINGLE_QUOTES.contains(&b))))
    {
        return Err(format!(
            "{path}: a path holding a backslash before a single quote, or ending in one, is not typed: \
             fish, if started in the pane, would read it as escaping the quote and run what follows"
        ));
    }
    Ok(quote_for_program(program, path))
}

/// The quotes PowerShell ends a single-quoted string on, besides `'`.
const CURLY_SINGLE_QUOTES: [char; 4] = ['\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'];

/// What a line typed into a pane's shell — the one [`interactive`] would
/// start now — starts with to print `text` before the rest runs. `text`
/// must be plain words: cmd has no quoting `echo` honours, so it gets
/// them bare.
pub fn say_first(text: &str) -> String {
    let program = configured()
        .map(|(shell, _)| shell)
        .unwrap_or_else(platform_default);
    say_first_for(Kind::of(&program), text)
}

fn say_first_for(kind: Kind, text: &str) -> String {
    match kind {
        // cmd's `echo` prints its quotes and its `;`: `&` is its separator.
        Kind::Cmd => format!("echo {text} & "),
        // Windows PowerShell 5.1 has no `&&`; every one of these takes `;`.
        Kind::Posix | Kind::PowerShell => format!("echo {}; ", quote_for(kind, text)),
    }
}

/// `line`, typed into a pane's interactive shell — the shell [`quote_arg`]
/// quotes for — run with the environment variable `name` set to `value`,
/// and the shell's own as it was again once it is done, set or not. The
/// line as it is where that shell has no way to ([`with_env_for`]) or the
/// value would not arrive as itself ([`literal_everywhere`]). `name` goes
/// in as it is: a plain variable name, never one from outside.
pub fn with_env(name: &str, value: &str, line: &str) -> String {
    let program = configured()
        .map(|(shell, _)| shell)
        .unwrap_or_else(platform_default);
    with_env_for(Kind::of(&program), name, value, line)
}

fn with_env_for(kind: Kind, name: &str, value: &str, line: &str) -> String {
    if !literal_everywhere(value) {
        return line.to_string();
    }
    match kind {
        // For that one command: the shell's own is never touched.
        Kind::Posix => format!("{name}='{value}' {line}"),
        // `$env:` is the shell's own, so it is put back after, even when
        // the line fails or is interrupted; put back as `$null` when it
        // had none, which removes it.
        Kind::PowerShell => {
            format!("& {{ $was = $env:{name}; $env:{name} = '{value}'; try {{ {line} }} finally {{ $env:{name} = $was }} }}")
        }
        // cmd has no `finally` to put it back with, and a `set` would stay.
        Kind::Cmd => line.to_string(),
    }
}

/// `line`, typed into a pane's interactive shell, run with the variable
/// `name` set to `value` — quoted for that shell as any argument is
/// ([`quote_arg`]), so a path holding a `'` (a home named O'Brien) arrives
/// as itself — and the shell's own as it was again after. Unlike
/// [`with_env`], None rather than the line without it, where the shell has
/// no way to set one for one command ([`Kind::Cmd`]) or the value is not
/// one line: for a start that must not go on without it, as an Antigravity
/// role's prompt (`agents::with_launch_env`).
pub fn env_for(name: &str, value: &str, line: &str) -> Option<String> {
    let program = configured()
        .map(|(shell, _)| shell)
        .unwrap_or_else(platform_default);
    env_for_program(&program, name, value, line)
}

fn env_for_program(program: &str, name: &str, value: &str, line: &str) -> Option<String> {
    if value.is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    let quoted = quote_for_program(program, value);
    match Kind::of(program) {
        // For that one command: the shell's own is never touched.
        Kind::Posix => Some(format!("{name}={quoted} {line}")),
        // As `with_env_for`'s: put back after, even on a failure or ^C.
        Kind::PowerShell => Some(format!(
            "& {{ $was = $env:{name}; $env:{name} = {quoted}; try {{ {line} }} finally {{ $env:{name} = $was }} }}"
        )),
        // cmd has no `finally` to put it back with, and a `set` would stay.
        Kind::Cmd => None,
    }
}

/// Whether `value` reads as itself between the single quotes
/// [`with_env_for`] puts it in. Rather than escape each shell's corner
/// cases, refuse what could end the quotes — PowerShell's typographic ones included, and a
/// trailing `\`, which fish reads with the closing `'` as an escaped quote
/// — what fish reads as one backslash (`\\`, so a UNC path such as
/// `\\server\share` is refused and its resume goes without it), what cmd
/// expands even inside quotes (`%`, `!`), or what ends the line.
fn literal_everywhere(value: &str) -> bool {
    !value.is_empty()
        && !value.ends_with('\\')
        && !value.contains(r"\\")
        && !value.chars().any(|c| {
            c.is_control()
                || matches!(
                    c,
                    '\'' | '"' | '%' | '!' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{201C}' | '\u{201D}' | '\u{201E}'
                )
        })
}

/// Whether the shell a line typed into a pane goes to reads `"$(…)"` as
/// one word holding a command's output.
pub fn takes_command_substitution() -> bool {
    let program = configured()
        .map(|(shell, _)| shell)
        .unwrap_or_else(platform_default);
    substitutes(&program)
}

/// The shells known to: not every one [`Kind::Posix`] takes in — Nushell
/// does not. fish does since 3.4.
fn substitutes(program: &str) -> bool {
    matches!(stem(program).as_str(), "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish")
}

/// `arg` as one word for a `kind` shell, whatever it holds.
pub(crate) fn quote_for(kind: Kind, arg: &str) -> String {
    match kind {
        // Inside single quotes nothing is special but the quote itself,
        // which closes, is escaped bare, and reopens. Not fish's way: it
        // reads escapes inside them (`quote_for_program`).
        Kind::Posix => format!("'{}'", arg.replace('\'', r"'\''")),
        // PowerShell's single-quoted strings are verbatim, but it ends one
        // on any of `'` ‘ ’ ‚ ‛, not on `'` alone: doubling only `'` let a
        // value holding a ’ close the string and run what followed. Each
        // of them doubled stands for itself.
        Kind::PowerShell => {
            let mut quoted = String::from("'");
            for c in arg.chars() {
                if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
                    quoted.push(c);
                }
                quoted.push(c);
            }
            quoted.push('\'');
            quoted
        }
        // cmd has no escape inside double quotes, so a double quote cannot
        // be carried at all; it becomes a single one rather than ending the
        // argument early.
        Kind::Cmd => format!("\"{}\"", arg.replace('"', "'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_is_detected_from_the_program_name() {
        assert_eq!(Kind::of(r"C:\Program Files\PowerShell\7\pwsh.exe"), Kind::PowerShell);
        assert_eq!(Kind::of(r"C:\Windows\System32\cmd.exe"), Kind::Cmd);
        assert_eq!(Kind::of("/bin/zsh"), Kind::Posix);
        assert_eq!(Kind::of(r"C:\Program Files\Git\bin\bash.exe"), Kind::Posix);
    }

    #[test]
    fn only_known_shells_are_handed_a_command_substitution() {
        for shell in ["/bin/zsh", "/bin/bash", "/opt/homebrew/bin/fish", "/bin/sh", r"C:\Program Files\Git\bin\bash.exe"] {
            assert!(substitutes(shell), "{shell}");
        }
        for shell in ["/opt/homebrew/bin/nu", r"C:\Program Files\PowerShell\7\pwsh.exe", r"C:\Windows\System32\cmd.exe", "/usr/local/bin/xonsh", ""] {
            assert!(!substitutes(shell), "{shell}");
        }
    }

    /// A fresh directory for one test's `.zshenv`.
    #[cfg(unix)]
    fn zsh_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("mirador-zsh-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// A shell command with none of this process's ZDOTDIR, whatever pane
    /// the tests run in.
    #[cfg(unix)]
    fn shell(program: &str) -> CommandBuilder {
        let mut cmd = CommandBuilder::new(program);
        cmd.env_remove("ZDOTDIR");
        cmd.env_remove("MIRADOR_ZDOTDIR");
        cmd
    }

    #[cfg(unix)]
    #[test]
    fn zsh_reads_mirador_s_zshenv_first() {
        let dir = zsh_dir("plain");
        let mut cmd = shell("/bin/zsh");
        integrate_zsh(&mut cmd, &dir);
        assert_eq!(cmd.get_env("ZDOTDIR"), Some(dir.as_os_str()));
        assert_eq!(cmd.get_env("MIRADOR_ZDOTDIR"), None, "there was no ZDOTDIR to restore");
        let zshenv = std::fs::read_to_string(dir.join(".zshenv")).unwrap();
        assert!(zshenv.contains("mira completions zsh"), "{zshenv}");
    }

    /// Written whole and renamed into place: a rewrite leaves the one
    /// file, never a temporary one beside it.
    #[cfg(unix)]
    #[test]
    fn the_zshenv_is_replaced_whole() {
        let dir = zsh_dir("whole");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".zshenv"), "stale").unwrap();
        for _ in 0..2 {
            integrate_zsh(&mut shell("/bin/zsh"), &dir);
        }
        let files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(files, [".zshenv"]);
        assert_eq!(std::fs::read_to_string(dir.join(".zshenv")).unwrap(), include_str!("shell-integration.zsh"));
    }

    #[cfg(unix)]
    #[test]
    fn a_persons_own_zdotdir_is_kept_to_restore() {
        let dir = zsh_dir("theirs");
        let theirs = std::env::temp_dir().join("their-zdotdir");
        let mut cmd = shell("/opt/homebrew/bin/zsh");
        cmd.env("ZDOTDIR", &theirs);
        integrate_zsh(&mut cmd, &dir);
        assert_eq!(cmd.get_env("ZDOTDIR"), Some(dir.as_os_str()));
        assert_eq!(cmd.get_env("MIRADOR_ZDOTDIR"), Some(theirs.as_os_str()));
    }

    #[cfg(unix)]
    #[test]
    fn other_shells_are_left_alone() {
        for program in ["/bin/bash", "/opt/homebrew/bin/fish", "/bin/sh"] {
            let dir = zsh_dir("other");
            let mut cmd = shell(program);
            integrate_zsh(&mut cmd, &dir);
            assert_eq!(cmd.get_env("ZDOTDIR"), None, "{program}");
            assert!(!dir.exists(), "{program} has nothing written for it");
        }
    }

    #[test]
    fn run_command_passes_the_command_through() {
        let dbg = format!("{:?}", run_command("npm test", None));
        assert!(dbg.contains("npm test"), "got: {dbg}");
    }

    /// Never interactive: job control would move the command into its own
    /// process group, and closing a pane signals the group — a dev server
    /// would survive its pane. The PATH that costs us is injected instead.
    #[cfg(unix)]
    #[test]
    fn run_command_is_not_interactive() {
        let dbg = format!("{:?}", run_command("claude --resume abc", None));
        assert!(dbg.contains("-lc"), "got: {dbg}");
        assert!(!dbg.contains("-ilc"), "job control breaks pane close: {dbg}");
    }

    /// The regression that broke `claude --resume`: one slow lookup used
    /// to be cached as a permanent failure, so every later command pane
    /// ran with launchd's PATH. A miss must stay retryable.
    #[cfg(unix)]
    #[test]
    fn a_failed_path_lookup_is_not_remembered() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        static CACHE: OnceLock<String> = OnceLock::new();
        let cached_path = |cache, resolve| cached(cache, resolve).map(String::as_str);
        static CALLS: AtomicUsize = AtomicUsize::new(0);

        let flaky = || {
            // Fails the first time, as a blown deadline would.
            match CALLS.fetch_add(1, Ordering::SeqCst) {
                0 => None,
                _ => Some("/usr/bin:/opt/real".to_string()),
            }
        };

        assert_eq!(cached_path(&CACHE, flaky), None);
        assert_eq!(cached_path(&CACHE, flaky), Some("/usr/bin:/opt/real"));
        assert_eq!(CALLS.load(Ordering::SeqCst), 2, "the failure must be retried");

        // And a success is memoized: no third shell is ever spawned.
        assert_eq!(cached_path(&CACHE, flaky), Some("/usr/bin:/opt/real"));
        assert_eq!(CALLS.load(Ordering::SeqCst), 2, "a hit must not re-resolve");
    }

    /// A background lookup starts only when none is running and none
    /// started within the gap: a slow or hung rc file is run at most once
    /// a minute, however often usage asks.
    #[cfg(unix)]
    #[test]
    fn a_background_lookup_waits_for_the_last_and_for_the_gap() {
        let t0 = Instant::now();
        let mut gate = Gate { in_flight: false, last: None };
        assert!(gate.begin(t0), "the first one starts");
        assert!(!gate.begin(t0 + Duration::from_secs(1)), "not while it runs");
        gate.in_flight = false;
        assert!(!gate.begin(t0 + Duration::from_secs(30)), "not within the gap of the last");
        assert!(gate.begin(t0 + RETRY_GAP), "one after the gap");
        assert!(!gate.begin(t0 + RETRY_GAP * 3), "and again not while that one runs");
    }

    /// The whole point: a tool on the interactive PATH must be reachable.
    #[cfg(target_os = "macos")]
    #[test]
    fn interactive_path_finds_what_a_login_shell_misses() {
        let Some(path) = interactive_path() else {
            return; // no usable login shell on this machine
        };
        assert!(path.contains('/'), "got: {path:?}");
    }

    #[test]
    fn the_shells_env_says_whether_an_anthropic_key_is_set() {
        let key = |line: &str| parse_env(&format!("HOME=/h\nPATH=/usr/bin:/opt/x\n{line}\nTERM=x\n")).map(|e| e.anthropic_key);
        assert_eq!(key("ANTHROPIC_API_KEY=sk-test-123"), Some(true));
        assert_eq!(key("ANTHROPIC_API_KEY="), Some(false));
        assert_eq!(key("OTHER=1"), Some(false));
        // The PATH is still what the lookup is for: without one, no answer.
        assert_eq!(parse_env("ANTHROPIC_API_KEY=sk-test\n"), None);
        assert_eq!(parse_env("PATH=/usr/bin\n").map(|e| e.path), Some("/usr/bin".to_string()));
    }

    #[test]
    fn quotes_arguments_per_shell() {
        assert_eq!(quote_for(Kind::Posix, "plan; rm -rf ~"), "'plan; rm -rf ~'");
        assert_eq!(quote_for(Kind::Posix, "it's $HOME"), r"'it'\''s $HOME'");
        assert_eq!(quote_for(Kind::PowerShell, "it's $env:HOME"), "'it''s $env:HOME'");
        assert_eq!(quote_for(Kind::Cmd, r#"say "hi""#), r#""say 'hi'""#);
        assert_eq!(quote_for(Kind::Posix, ""), "''");
    }

    #[test]
    fn says_something_first_in_each_shell_s_own_words() {
        let text = "Not found, starting anew.";
        assert_eq!(say_first_for(Kind::Posix, text), "echo 'Not found, starting anew.'; ");
        assert_eq!(say_first_for(Kind::PowerShell, text), "echo 'Not found, starting anew.'; ");
        assert_eq!(say_first_for(Kind::Cmd, text), "echo Not found, starting anew. & ");
    }

    #[test]
    fn runs_a_line_with_a_variable_per_shell() {
        let run = |kind, value| with_env_for(kind, "CLAUDE_CONFIG_DIR", value, "claude --resume a1");
        assert_eq!(run(Kind::Posix, "/home/me/.claude miro"), "CLAUDE_CONFIG_DIR='/home/me/.claude miro' claude --resume a1");
        assert_eq!(
            run(Kind::PowerShell, r"C:\Users\me\.claude miro"),
            r"& { $was = $env:CLAUDE_CONFIG_DIR; $env:CLAUDE_CONFIG_DIR = 'C:\Users\me\.claude miro'; try { claude --resume a1 } finally { $env:CLAUDE_CONFIG_DIR = $was } }"
        );
        // cmd could not put it back: the line goes without.
        assert_eq!(run(Kind::Cmd, r"C:\Users\me\.claude miro"), "claude --resume a1");
    }

    /// `env_for` quotes the value as the shell quotes any argument, a
    /// quote in it included, and says when it cannot, rather than dropping
    /// the variable.
    #[test]
    fn sets_a_variable_quoted_for_its_shell_or_says_it_cannot() {
        let line = "agy --model 'm' -i 'go'";
        let file = r"C:\Users\O'Brien\AppData\Roaming\mirador\prompts\scout.md";
        assert_eq!(
            env_for_program("/bin/zsh", "MIRA_AGY_PROMPT", file, line).unwrap(),
            format!(r"MIRA_AGY_PROMPT='C:\Users\O'\''Brien\AppData\Roaming\mirador\prompts\scout.md' {line}")
        );
        assert_eq!(
            env_for_program("/opt/homebrew/bin/fish", "MIRA_AGY_PROMPT", "/home/James' Files/scout.md", line).unwrap(),
            format!(r"MIRA_AGY_PROMPT='/home/James\' Files/scout.md' {line}")
        );
        assert_eq!(
            env_for_program(r"C:\Program Files\PowerShell\7\pwsh.exe", "MIRA_AGY_PROMPT", file, line).unwrap(),
            format!(
                r"& {{ $was = $env:MIRA_AGY_PROMPT; $env:MIRA_AGY_PROMPT = 'C:\Users\O''Brien\AppData\Roaming\mirador\prompts\scout.md'; try {{ {line} }} finally {{ $env:MIRA_AGY_PROMPT = $was }} }}"
            )
        );
        for program in ["/bin/zsh", r"C:\Program Files\PowerShell\7\pwsh.exe"] {
            assert_eq!(env_for_program(program, "MIRA_AGY_PROMPT", "a\nb", line), None, "{program}");
            assert_eq!(env_for_program(program, "MIRA_AGY_PROMPT", "", line), None, "{program}");
        }
        assert_eq!(env_for_program(r"C:\Windows\System32\cmd.exe", "MIRA_AGY_PROMPT", file, line), None);
    }

    /// The child gets the path itself, a quote in it included.
    #[cfg(windows)]
    #[test]
    fn powershell_hands_a_quoted_path_to_the_child_as_itself() {
        // ASCII only: cmd's `set` prints in the console's code page.
        let value = r"C:\Users\O'Brien\mirador prompts\scout.md";
        let shells = [Some("pwsh.exe"), Some("powershell.exe")];
        let line = env_for_program("pwsh.exe", "MIRADOR_ENV_FOR_TEST", value, "cmd /D /C set MIRADOR_ENV_FOR_TEST").unwrap();
        let mut ran = false;
        for shell in shells.into_iter().flatten() {
            let Ok(out) = std::process::Command::new(shell).args(["-NoProfile", "-NonInteractive", "-Command", &line]).output()
            else {
                continue;
            };
            ran = true;
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(text.lines().any(|l| l.trim_end() == format!("MIRADOR_ENV_FOR_TEST={value}")), "{shell}: {text}");
        }
        assert!(ran, "no PowerShell to run");
    }

    /// What could end its quotes, read as something else inside them, or
    /// end the line is refused, never escaped: the line goes without it.
    #[test]
    fn a_value_that_would_not_arrive_as_itself_is_refused() {
        let refused = [
            '\'', '"', '%', '!', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}', '\u{201C}', '\u{201D}', '\u{201E}',
            '\n', '\r', '\t', '\0', '\u{1b}', '\u{7f}', '\u{85}',
        ];
        let line = "claude --resume a1";
        for kind in [Kind::Posix, Kind::PowerShell] {
            let run = |value: &str| with_env_for(kind, "X", value, line);
            for c in refused {
                assert_eq!(run(&format!("/a{c}b")), line, "{kind:?} {c:?}");
            }
            assert_eq!(run(""), line);
            assert_eq!(run(r"C:\a\"), line, "fish reads \\' as a quote");
            // fish reads `\\` as one backslash, so a UNC path goes too.
            assert_eq!(run(r"/tmp/a\\b"), line);
            assert_eq!(run(r"\\server\share\.claude"), line);
            // A single backslash, and what other shells would read, are
            // plain text inside these quotes.
            assert_ne!(run(r"C:\Users\me\.claude-miro"), line);
            assert_ne!(run(r"C:\a b\$HOME;&|`x`(y)*^<>"), line);
        }
    }

    /// Run for real, in PowerShell 7 and in the Windows PowerShell it falls
    /// back to: the command sees the value exactly, and the shell's own
    /// variable is what it was after — gone again when it had none.
    #[cfg(windows)]
    #[test]
    fn powershell_runs_a_line_with_a_variable_and_puts_its_own_back() {
        let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let windows_powershell = PathBuf::from(system_root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let shells = [find_program("pwsh.exe"), Some(windows_powershell).filter(|p| p.is_file())];
        let value = r"C:\Users\me\.claude miro $HOME;&|`x`(y)";
        let line = with_env_for(Kind::PowerShell, "MIRADOR_WITH_ENV_TEST", value, "cmd /D /C set MIRADOR_WITH_ENV_TEST");
        let after = "if (Test-Path env:MIRADOR_WITH_ENV_TEST) { $env:MIRADOR_WITH_ENV_TEST } else { 'unset' }";
        for shell in shells.into_iter().flatten() {
            for (before, expected) in [("", "unset"), ("$env:MIRADOR_WITH_ENV_TEST = 'before'; ", "before")] {
                let out = std::process::Command::new(&shell)
                    .args(["-NoLogo", "-NoProfile", "-Command", &format!("{before}{line}; {after}")])
                    .env_remove("MIRADOR_WITH_ENV_TEST")
                    .output()
                    .unwrap();
                let out = String::from_utf8_lossy(&out.stdout);
                let seen = format!("MIRADOR_WITH_ENV_TEST={value}");
                assert_eq!(out.lines().collect::<Vec<_>>(), [seen.as_str(), expected], "{shell:?}");
            }
        }
    }

    /// Run for real: the command sees the value exactly, and the shell's
    /// own variable is what it was after, set or not.
    #[cfg(unix)]
    #[test]
    fn sh_runs_a_line_with_a_variable_and_leaves_its_own() {
        let value = "/tmp/a dir/$HOME;&|`x`(y)*";
        let line = with_env_for(Kind::Posix, "MIRADOR_WITH_ENV_TEST", value, "printenv MIRADOR_WITH_ENV_TEST");
        for (before, expected) in [("", "unset"), ("MIRADOR_WITH_ENV_TEST=before; ", "before")] {
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("{before}{line}; printf '%s' \"${{MIRADOR_WITH_ENV_TEST-unset}}\""))
                .env_remove("MIRADOR_WITH_ENV_TEST")
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{value}\n{expected}"));
        }
    }

    const BASH: &str = "/bin/bash";
    const ZSH: &str = "/bin/zsh";
    const FISH: &str = "/opt/homebrew/bin/fish";
    const PWSH: &str = r"C:\Program Files\PowerShell\7\pwsh.exe";
    const CMD: &str = r"C:\Windows\System32\cmd.exe";

    /// A file's name is anyone's to choose: whatever it holds, the path
    /// typed is one word the shell reads literally, never code it runs.
    #[test]
    fn a_path_is_quoted_as_one_literal_word() {
        for shell in [BASH, ZSH, FISH, PWSH] {
            for path in ["/tmp/report$(calc).png", "/tmp/a`calc`.png", "/tmp/a b.png"] {
                assert_eq!(quote_path_for(shell, path).unwrap(), format!("'{path}'"), "{shell}");
            }
        }
        for shell in [BASH, ZSH] {
            assert_eq!(quote_path_for(shell, "/tmp/it's.png").unwrap(), r"'/tmp/it'\''s.png'");
        }
        assert_eq!(quote_path_for(PWSH, "C:\\it\u{2019}s.png").unwrap(), "'C:\\it\u{2019}\u{2019}s.png'");
        assert_eq!(quote_path_for(CMD, r"C:\My Files\a b.png").unwrap(), r#""C:\My Files\a b.png""#);
    }

    /// fish reads `\'` and `\\` inside single quotes: POSIX's quoting of
    /// `a\'; touch pwned; #` would end the string at `\'\''` and run
    /// `touch`. Escaped fish's way, both stand for themselves.
    #[test]
    fn fish_escapes_its_quote_and_backslash_inside_single_quotes() {
        assert_eq!(quote_for_program(FISH, r"a\'; touch pwned; #"), r"'a\\\'; touch pwned; #'");
        assert_eq!(quote_for_program(FISH, r"C:\x\$(calc).png"), r"'C:\\x\\$(calc).png'");
        assert_eq!(quote_for_program(FISH, "it's"), r"'it\'s'");
        assert_eq!(quote_path_for(FISH, r"a\'; touch pwned; #").unwrap(), r"'a\\\'; touch pwned; #'");
    }

    /// cmd expands `%VAR%` and `!VAR!` even inside double quotes, with no
    /// plain escape there: such a path is refused, by name, not typed.
    #[test]
    fn cmd_refuses_a_path_it_would_expand() {
        for path in [r"C:\tmp\50%.png", r"C:\tmp\wow!.png"] {
            let err = quote_path_for(CMD, path).unwrap_err();
            assert!(err.contains(path) && err.contains("cmd"), "{err}");
        }
    }

    /// A remote pane's shell is POSIX, whatever shell this machine has.
    #[test]
    fn a_remote_path_is_quoted_for_a_posix_shell() {
        assert_eq!(quote_path("/home/me/50%! it's.png", true).unwrap(), r"'/home/me/50%! it'\''s.png'");
    }

    /// A curly single quote ends PowerShell's quoting, and a person may
    /// start `pwsh` inside any pane: outside PowerShell's own quoting, such
    /// a path is refused, by name, rather than typed.
    #[test]
    fn a_path_holding_a_curly_single_quote_is_typed_only_for_powershell() {
        for q in ['\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'] {
            let path = format!("/tmp/a{q}$(calc){q}.png");
            for shell in [BASH, ZSH, FISH, CMD] {
                let err = quote_path_for(shell, &path).unwrap_err();
                assert!(err.contains(&path), "{shell}: {err}");
            }
            let err = quote_path(&path, true).unwrap_err();
            assert!(err.contains(&path), "remote: {err}");
            assert_eq!(quote_path_for(PWSH, &path).unwrap(), format!("'/tmp/a{q}{q}$(calc){q}{q}.png'"));
        }
        for path in ["/tmp/it's.png", "/tmp/a b.png"] {
            for shell in [BASH, ZSH, FISH, PWSH] {
                assert!(quote_path_for(shell, path).is_ok(), "{shell}: {path}");
            }
            assert!(quote_path(path, true).is_ok(), "remote: {path}");
        }
    }

    /// fish reads `\'` inside single quotes as an escaped quote, and a
    /// person may start fish inside a PowerShell pane: PowerShell's quoting
    /// of a backslash before a quote, or at the end before the closing
    /// one, is refused there, by name.
    #[test]
    fn powershell_refuses_a_backslash_before_a_single_quote() {
        for q in ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'] {
            let path = format!(r"C:\x\{q}$(calc){q}.png");
            let err = quote_path_for(PWSH, &path).unwrap_err();
            assert!(err.contains(&path), "{err}");
        }
        let err = quote_path_for(PWSH, r"C:\").unwrap_err();
        assert!(err.contains(r"C:\"), "{err}");
        assert_eq!(quote_path_for(BASH, r"C:\").unwrap(), r"'C:\'");
        let path = r"C:\x\'$(calc)'.png";
        assert_eq!(quote_path_for(BASH, path).unwrap(), r"'C:\x\'\''$(calc)'\''.png'");
        assert_eq!(quote_path_for(FISH, path).unwrap(), r"'C:\\x\\\'$(calc)\'.png'");
        for path in ["it's.png", r"C:\x\it's.png", r"C:\My Files\a b.png"] {
            assert!(quote_path_for(PWSH, path).is_ok(), "{path}");
        }
    }

    /// Why the refusal: what `pwsh` makes of a name quoted the POSIX way.
    /// The curly quote ends the string and the command after it runs.
    /// Skipped where `pwsh` is not installed.
    #[cfg(unix)]
    #[test]
    fn powershell_runs_what_follows_a_curly_quote_in_posix_quoting() {
        let pwsh = std::env::var_os("PATH")
            .and_then(|paths| std::env::split_paths(&paths).map(|dir| dir.join("pwsh")).find(|p| p.is_file()));
        let Some(pwsh) = pwsh else {
            eprintln!("pwsh not found on PATH: skipped");
            return;
        };
        let name = "a\u{2019}; Write-Output INJECTED; \u{2019}.png";
        assert!(quote_path_for(BASH, name).is_err());
        let script = format!(
            "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); Write-Output {}",
            quote_for(Kind::Posix, name)
        );
        let out = std::process::Command::new(&pwsh)
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .unwrap();
        let printed = String::from_utf8(out.stdout).unwrap();
        assert!(printed.lines().any(|l| l == "INJECTED"), "{printed}{}", String::from_utf8_lossy(&out.stderr));
    }

    /// What bash makes of a quoted path: the name comes back unchanged,
    /// and nothing in it runs.
    #[cfg(unix)]
    #[test]
    fn bash_reads_a_quoted_path_back_unchanged() {
        let names = ["report$(echo INJECTED).png", "a`echo INJECTED`.png", "it's $HOME.png", "a  b.png"];
        let script = names
            .iter()
            .map(|n| format!("printf '%s\\n' {}", quote_path_for(BASH, n).unwrap()))
            .collect::<Vec<_>>()
            .join("; ");
        let out = std::process::Command::new("/bin/bash").args(["--norc", "--noprofile", "-c", &script]).output().unwrap();
        let printed = String::from_utf8(out.stdout).unwrap();
        assert_eq!(printed.lines().collect::<Vec<_>>(), names);
    }

    /// PowerShell ends a single-quoted string on the curly single quotes
    /// as well as on `'`; doubled, each stands for itself.
    #[test]
    fn powershell_doubles_the_curly_single_quotes_too() {
        for q in ['\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'] {
            assert_eq!(quote_for(Kind::PowerShell, &format!("it{q}s")), format!("'it{q}{q}s'"), "U+{:04X}", u32::from(q));
        }
    }

    /// What PowerShell itself makes of a quoted value: a quote that would
    /// end the string, with a command after it, comes back as text and the
    /// command never runs. In PowerShell 7 and in Windows PowerShell 5.1,
    /// whichever are installed.
    #[cfg(windows)]
    #[test]
    fn powershell_reads_a_quoted_value_back_unchanged() {
        let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let windows_powershell = PathBuf::from(system_root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let shells: Vec<PathBuf> = find_program("pwsh.exe")
            .into_iter()
            .chain(windows_powershell.is_file().then_some(windows_powershell))
            .collect();
        let mut values: Vec<String> = ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}']
            .iter()
            .map(|q| format!("{q}; Write-Output INJECTED; {q}"))
            .collect();
        values.push("it's \u{2018}a\u{2019} \u{201A}b\u{201B}; Write-Output INJECTED".into());
        // Out as UTF-8, whatever code page the console is in: the curly
        // quotes are not in the OEM ones.
        let script = std::iter::once("[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)".to_string())
            .chain(values.iter().map(|value| format!("Write-Output {}", quote_for(Kind::PowerShell, value))))
            .collect::<Vec<_>>()
            .join("; ");
        for shell in shells {
            let out = std::process::Command::new(&shell)
                .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &script])
                .output()
                .unwrap();
            let printed = String::from_utf8(out.stdout).unwrap();
            let lines: Vec<&str> = printed.lines().collect();
            assert!(!lines.contains(&"INJECTED"), "{} ran the command after a quote: {lines:?}", shell.display());
            assert_eq!(lines, values, "{}: {}", shell.display(), String::from_utf8_lossy(&out.stderr));
        }
    }
}
