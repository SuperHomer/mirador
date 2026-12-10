//! `mira claude-statusline`, as Claude Code runs it in front of a user's
//! own status line: the user's command gets the same stdin, its output is
//! ours, and the plan's limits are kept on the side.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const STATUSLINE: &str =
    r#"{"model":{"display_name":"Opus"},"rate_limits":{"five_hour":{"used_percentage":40,"resets_at":1795590902}}}"#;

/// Runs the real `mira claude-statusline` with `args`, `input` on its
/// stdin and `home` as its home: its stdout and exit code.
fn statusline(home: &Path, args: &[&str], input: &str) -> (String, i32) {
    statusline_in(home, None, args, input)
}

/// [`statusline`], as Claude Code runs it on the account in `config_dir`:
/// with that `CLAUDE_CONFIG_DIR`, or none.
fn statusline_in(home: &Path, config_dir: Option<&Path>, args: &[&str], input: &str) -> (String, i32) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mira"));
    match config_dir {
        Some(dir) => command.env("CLAUDE_CONFIG_DIR", dir),
        None => command.env_remove("CLAUDE_CONFIG_DIR"),
    };
    let mut child = command
        .arg("claude-statusline")
        .args(args)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("XDG_DATA_HOME", home.join("data"))
        .env("APPDATA", home.join("data"))
        .env("PATH", path_with_sh())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.stderr.is_empty(), "nothing on stderr: {}", String::from_utf8_lossy(&out.stderr));
    (String::from_utf8(out.stdout).unwrap(), out.status.code().unwrap())
}

/// The PATH the wrapper runs with: this machine's, and on Windows, where
/// it may not reach `sh`, Git for Windows' `usr/bin` in front of it, as
/// Git Bash (which Claude Code runs a status line through) has it.
fn path_with_sh() -> OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    if cfg!(unix) || dir_with(&path, "sh.exe").is_some() {
        return path;
    }
    let git = dir_with(&path, "git.exe").expect("git on PATH: Git for Windows has the sh a status line runs with");
    let usr_bin = git
        .ancestors()
        .map(|d| d.join("usr").join("bin"))
        .find(|d| d.join("sh.exe").is_file())
        .unwrap_or_else(|| panic!("no usr/bin/sh.exe above {}", git.display()));
    std::env::join_paths(std::iter::once(usr_bin).chain(std::env::split_paths(&path))).unwrap()
}

/// The first directory on `path` holding `exe`.
fn dir_with(path: &OsStr, exe: &str) -> Option<PathBuf> {
    std::env::split_paths(path).find(|d| d.join(exe).is_file())
}

/// Wherever the platform's data directory puts it, under `home`.
fn snapshot(home: &Path) -> Option<PathBuf> {
    fn find(dir: &Path) -> Option<PathBuf> {
        std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
            let path = e.path();
            if path.is_dir() {
                find(&path)
            } else {
                (path.file_name()? == "claude-limits.json").then_some(path)
            }
        })
    }
    find(home)
}

fn temp_home(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mira-statusline-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_users_status_line_gets_the_same_input_and_its_output_is_ours() {
    let home = temp_home("run");
    let (out, code) = statusline(&home, &["--run", "printf 'line: '; cat; exit 3"], STATUSLINE);
    assert_eq!(out, format!("line: {STATUSLINE}"));
    assert_eq!(code, 3, "the command's exit code is ours");
    let saved = cmux_core::usage::read_claude_limits(&snapshot(&home).expect("a snapshot")).unwrap();
    assert_eq!((saved.windows.len(), saved.windows[0].used_percent), (1, 40.0));
}

#[test]
fn without_a_command_it_prints_nothing_and_input_it_cannot_read_is_no_error() {
    let home = temp_home("bare");
    assert_eq!(statusline(&home, &[], STATUSLINE), (String::new(), 0));
    assert!(snapshot(&home).is_some());
    let other = temp_home("garbage");
    assert_eq!(statusline(&other, &["--run", "echo still"], "{not json"), ("still\n".to_string(), 0));
    assert_eq!(snapshot(&other), None, "nothing to keep");
}

/// Every snapshot under `home`, by file name, with what each was saved at.
fn snapshots(home: &Path) -> Vec<(String, u64)> {
    fn find(dir: &Path, found: &mut Vec<(String, u64)>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                find(&path, found);
            } else if name.starts_with("claude-limits") && name.ends_with(".json") {
                found.push((name, cmux_core::usage::read_claude_limits(&path).unwrap().saved_at));
            }
        }
    }
    let mut found = Vec::new();
    find(home, &mut found);
    found.sort();
    found
}

#[test]
fn each_account_keeps_its_own_snapshot() {
    let home = temp_home("accounts");
    let (a, b) = (home.join(".claude-a"), home.join(".claude-b"));
    statusline_in(&home, Some(&a), &[], STATUSLINE);
    let after_a = snapshots(&home);
    assert_eq!(after_a.len(), 1, "{after_a:?}");
    assert_ne!(after_a[0].0, "claude-limits.json", "not the default account's");
    // The same directory with a trailing separator is the same account.
    std::thread::sleep(std::time::Duration::from_millis(5));
    statusline_in(&home, Some(&PathBuf::from(format!("{}/", a.display()))), &[], STATUSLINE);
    let again = snapshots(&home);
    assert_eq!(again.len(), 1, "{again:?}");
    assert!(again[0].1 > after_a[0].1, "rewritten, not a second file");

    // B's is another file, and A's is left as it was.
    statusline_in(&home, Some(&b), &[], STATUSLINE);
    let after_b = snapshots(&home);
    assert_eq!(after_b.len(), 2, "{after_b:?}");
    assert!(after_b.contains(&again[0]));
    // No CLAUDE_CONFIG_DIR, or an empty one, is the default account's.
    statusline_in(&home, Some(Path::new("")), &[], STATUSLINE);
    let names: Vec<String> = snapshots(&home).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names.len(), 3);
    assert!(names.contains(&"claude-limits.json".to_string()));
}

/// A status line drawn by `session`, its five hours `used` per cent, its
/// transcript under `home` as Claude Code names it.
fn drawn_by(home: &Path, session: &str, used: u32) -> String {
    let transcript = home.join(".claude").join("projects").join("-repo").join(format!("{session}.jsonl"));
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::OpenOptions::new().create(true).append(true).open(&transcript).unwrap();
    serde_json::json!({
        "session_id": session,
        "transcript_path": transcript,
        "rate_limits": { "five_hour": { "used_percentage": used, "resets_at": 1795590902 } },
    })
    .to_string()
}

fn sign_in(home: &Path, user: &str) {
    let json = format!(r#"{{"oauthAccount":{{"accountUuid":"{user}","organizationUuid":"org"}}}}"#);
    std::fs::write(home.join(".claude.json"), json).unwrap();
}

#[test]
fn a_session_left_on_the_old_account_does_not_overwrite_the_new_ones_limits() {
    let home = temp_home("switch");
    sign_in(&home, "a");
    statusline(&home, &[], &drawn_by(&home, "s-old", 10));
    let saved = || cmux_core::usage::read_claude_limits(&snapshot(&home).expect("a snapshot")).unwrap();
    let first = saved();
    assert_eq!((first.account.as_deref(), first.windows[0].used_percent), (Some("a/org"), 10.0));

    // Another session runs /login to B; s-old goes on drawing A's.
    sign_in(&home, "b");
    statusline(&home, &[], &drawn_by(&home, "s-old", 90));
    assert_eq!(saved(), first, "unchanged");
    statusline(&home, &[], &drawn_by(&home, "s-new", 30));
    let now = saved();
    assert_eq!((now.account.as_deref(), now.windows[0].used_percent), (Some("b/org"), 30.0));
}

/// Runs the real `mira claude-hook <event>` with `input` on its stdin, as
/// Claude Code runs it on the default account in `home`, with no app to
/// reach: its exit code, once it is done.
fn claude_hook(home: &Path, event: &str, input: &str) -> i32 {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mira"))
        .args(["claude-hook", event])
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("MIRA_SOCKET")
        .env_remove("MIRA_PANE")
        .env_remove("CLAUDE_JOB_DIR")
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("XDG_DATA_HOME", home.join("data"))
        .env("APPDATA", home.join("data"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap().status.code().unwrap()
}

#[test]
fn a_session_resumed_after_a_login_elsewhere_draws_the_new_accounts_limits() {
    let home = temp_home("resume");
    sign_in(&home, "a");
    statusline(&home, &[], &drawn_by(&home, "s-old", 10));
    let saved = || cmux_core::usage::read_claude_limits(&snapshot(&home).expect("a snapshot")).unwrap();
    sign_in(&home, "b");
    statusline(&home, &[], &drawn_by(&home, "s-old", 20));
    assert_eq!(saved().windows[0].used_percent, 10.0, "refused while it runs on A");

    let transcript = home.join(".claude").join("projects").join("-repo").join("s-old.jsonl");
    let start = serde_json::json!({ "session_id": "s-old", "source": "resume", "transcript_path": transcript });
    let began = std::time::Instant::now();
    assert_eq!(claude_hook(&home, "session-start", &start.to_string()), 0, "no app is no error");
    assert!(began.elapsed() < std::time::Duration::from_secs(5), "and no wait for one");
    statusline(&home, &[], &drawn_by(&home, "s-old", 30));
    let now = saved();
    assert_eq!((now.account.as_deref(), now.windows[0].used_percent), (Some("b/org"), 30.0));
}
