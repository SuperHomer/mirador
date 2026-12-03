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
enum Kind {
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
                cmd.arg(format!(". '{}'", script.replace('\'', "''")));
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
    quote_for(Kind::of(&program), arg)
}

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

fn quote_for(kind: Kind, arg: &str) -> String {
    match kind {
        // Inside single quotes nothing is special but the quote itself,
        // which closes, is escaped bare, and reopens. fish reads `\'`
        // outside quotes the same way; it does also unescape `\\` inside
        // them, so there a doubled backslash arrives as one.
        Kind::Posix => format!("'{}'", arg.replace('\'', r"'\''")),
        // PowerShell's single-quoted strings are verbatim; a quote doubles.
        Kind::PowerShell => format!("'{}'", arg.replace('\'', "''")),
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
}
