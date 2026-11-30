//! One environment variable of another process of this user: what a
//! Claude Code agent's `CLAUDE_CONFIG_DIR` is, which says the account it
//! runs on. Only the variable asked for is kept; the rest of the
//! environment, keys and tokens included, is skipped while parsing.
//!
//! Both sources are the environment the process started with, not one it
//! changed since — for an agent, the one its pane started it with.

/// `name`'s value in `pid`'s environment, if it is set there and can be
/// read: on macOS from `sysctl(KERN_PROCARGS2)`, on Linux from
/// `/proc/<pid>/environ`. None on Windows, where it is never read.
pub fn process_env_var(pid: u32, name: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        env_in_procargs(&macos::procargs(pid)?, name)
    }
    #[cfg(target_os = "linux")]
    {
        env_in_list(&std::fs::read(format!("/proc/{pid}/environ")).ok()?, name)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (pid, name);
        None
    }
}

/// `name`'s value in a list of `KEY=value` strings, each ended by a NUL,
/// as `/proc/<pid>/environ` holds them. The list stops at an empty string,
/// which is where KERN_PROCARGS2's environment ends.
#[cfg_attr(not(unix), allow(dead_code))]
fn env_in_list(bytes: &[u8], name: &str) -> Option<String> {
    let prefix = [name.as_bytes(), b"="].concat();
    bytes
        .split(|&b| b == 0)
        .take_while(|entry| !entry.is_empty())
        .find_map(|entry| entry.strip_prefix(prefix.as_slice()))
        .map(|value| String::from_utf8_lossy(value).into_owned())
}

/// `name`'s value in what `sysctl(KERN_PROCARGS2)` returns: `argc` as a
/// native `i32`, the executable's path ended by a NUL, NULs padding it to
/// a word, `argc` arguments each ended by a NUL, then the environment in
/// the same form, ended by an empty string (after which come the strings
/// the kernel adds for itself, `executable_path=…`, never read).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn env_in_procargs(buf: &[u8], name: &str) -> Option<String> {
    let argc = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?);
    let mut rest = &buf[4..];
    // The executable's path, then its padding.
    let path_end = rest.iter().position(|&b| b == 0)?;
    rest = &rest[path_end..];
    let start = rest.iter().position(|&b| b != 0)?;
    rest = &rest[start..];
    for _ in 0..argc.max(0) {
        let end = rest.iter().position(|&b| b == 0)?;
        rest = &rest[end + 1..];
    }
    env_in_list(rest, name)
}

#[cfg(target_os = "macos")]
mod macos {
    use libc::{c_int, c_void, sysctl, CTL_KERN, KERN_ARGMAX, KERN_PROCARGS2};

    /// `pid`'s arguments and environment, as the kernel keeps them; None
    /// for a process gone or another user's.
    pub fn procargs(pid: u32) -> Option<Vec<u8>> {
        let mut argmax: c_int = 0;
        let mut size = std::mem::size_of::<c_int>();
        let mut mib = [CTL_KERN, KERN_ARGMAX];
        let ok = unsafe {
            sysctl(mib.as_mut_ptr(), 2, &mut argmax as *mut _ as *mut c_void, &mut size, std::ptr::null_mut(), 0)
        };
        if ok != 0 || argmax <= 0 {
            return None;
        }
        let mut buf = vec![0u8; argmax as usize];
        let mut size = buf.len();
        let mut mib = [CTL_KERN, KERN_PROCARGS2, pid as c_int];
        let ok = unsafe {
            sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr() as *mut c_void, &mut size, std::ptr::null_mut(), 0)
        };
        if ok != 0 {
            return None;
        }
        buf.truncate(size);
        Some(buf)
    }
}

/// A process sleeping a few seconds with `name` set to `value`, once it
/// has started: before its exec, what it was started with is not there to
/// read. Not `/bin/sleep` itself on macOS, which shows no other process a
/// platform binary's environment; a copy of it is no platform binary, as
/// Claude Code is not.
#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
pub(crate) fn sleeping_child(name: &str, value: impl AsRef<std::ffi::OsStr>) -> std::process::Child {
    let sleep = if cfg!(target_os = "macos") {
        let copy = std::env::temp_dir().join(format!("mira-sleep-{}", std::process::id()));
        if !copy.exists() {
            let tmp = copy.with_extension(format!("{:?}", std::thread::current().id()).replace(|c: char| !c.is_alphanumeric(), ""));
            std::fs::copy("/bin/sleep", &tmp).unwrap();
            let _ = std::fs::rename(&tmp, &copy);
        }
        copy
    } else {
        "sleep".into()
    };
    let child = std::process::Command::new(sleep).arg("5").env(name, value).spawn().unwrap();
    let started = std::time::Instant::now();
    while process_env_var(child.id(), name).is_none() && started.elapsed() < std::time::Duration::from_secs(2) {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A KERN_PROCARGS2 buffer: `args` (the first is also the path), the
    /// padding the kernel puts after the path, `env`, and its own strings.
    fn procargs(args: &[&str], env: &[&str]) -> Vec<u8> {
        let mut buf = (args.len() as i32).to_ne_bytes().to_vec();
        buf.extend_from_slice(args[0].as_bytes());
        buf.extend_from_slice(&[0, 0, 0, 0]);
        for s in args.iter().chain(env) {
            buf.extend_from_slice(s.as_bytes());
            buf.push(0);
        }
        buf.extend_from_slice(b"\0executable_path=/bin/claude\0ptr_munge=\0");
        buf
    }

    #[test]
    fn procargs_give_the_one_variable_asked_for() {
        let buf = procargs(
            &["/bin/claude", "--model", "CLAUDE_CONFIG_DIR=/not/env"],
            &["HOME=/u", "CLAUDE_CONFIG_DIR=/work/.claude", "ANTHROPIC_API_KEY=sk-x"],
        );
        // An argument that looks like the variable is not the variable.
        assert_eq!(env_in_procargs(&buf, "CLAUDE_CONFIG_DIR").as_deref(), Some("/work/.claude"));
        assert_eq!(env_in_procargs(&buf, "HOME").as_deref(), Some("/u"));
        // A prefix of a name is not the name; past the environment's end
        // the kernel's own strings are not read.
        assert_eq!(env_in_procargs(&buf, "CLAUDE_CONFIG"), None);
        assert_eq!(env_in_procargs(&buf, "executable_path"), None);
        let unset = procargs(&["/bin/claude"], &["HOME=/u"]);
        assert_eq!(env_in_procargs(&unset, "CLAUDE_CONFIG_DIR"), None);
        let empty = procargs(&["/bin/claude"], &["CLAUDE_CONFIG_DIR="]);
        assert_eq!(env_in_procargs(&empty, "CLAUDE_CONFIG_DIR").as_deref(), Some(""));
    }

    #[test]
    fn a_short_or_cut_buffer_is_nothing() {
        assert_eq!(env_in_procargs(b"", "HOME"), None);
        assert_eq!(env_in_procargs(&[2, 0, 0, 0, b'/', b'x'], "HOME"), None);
        let mut cut = procargs(&["/bin/claude", "a", "b"], &["HOME=/u"]);
        cut[..4].copy_from_slice(&9i32.to_ne_bytes());
        assert_eq!(env_in_procargs(&cut, "HOME"), None);
    }

    #[test]
    fn proc_environ_is_a_list_of_entries() {
        assert_eq!(env_in_list(b"A=1\0CLAUDE_CONFIG_DIR=/w\0", "CLAUDE_CONFIG_DIR").as_deref(), Some("/w"));
        assert_eq!(env_in_list(b"A=1\0", "CLAUDE_CONFIG_DIR"), None);
    }

    #[test]
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn reads_a_child_s_variable() {
        let mut child = sleeping_child("MIRA_PROC_ENV_TEST", "/some/dir");
        let got = process_env_var(child.id(), "MIRA_PROC_ENV_TEST");
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(got.as_deref(), Some("/some/dir"));
    }
}
