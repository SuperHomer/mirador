//! The paths in a line of terminal output that a click can show: `ls`'s
//! bare names, a compiler's `src/main.rs:42:7`, `~/notes`, `C:\x\y.rs`,
//! `file:///…`. Only one that exists on this computer is a link.
//!
//! Everything but the final existence check is pure and the same on every
//! platform, so the Windows forms are tested on macOS too.

use std::path::{Path, PathBuf};

/// A word of a line that could be a path, before anyone looks on disk.
/// `start` and `end` count chars (Unicode scalars), `end` exclusive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// A candidate that names something that exists: where it is in the line,
/// and the path it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub start: usize,
    pub end: usize,
    pub path: String,
}

/// What a click on a link does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Show it selected in its folder.
    Reveal,
    /// Open the folder itself.
    OpenFolder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Absolute,
    Home,
    Relative,
}

const OPENERS: &[char] = &['"', '\'', '`', '(', '[', '{', '<'];
const CLOSERS: &[char] = &['"', '\'', '`', ')', ']', '}', '>', ',', ';', '.', ':', '!', '?'];

/// Every whitespace-separated word of `line`, stripped of the quotes and
/// brackets around it and the punctuation after it. Each is a candidate:
/// `ls` prints bare names, so whether one is a path is for the disk to say.
/// A web URL is not one.
pub fn find_in_line(line: &str) -> Vec<Candidate> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let mut end = i;
        while end < chars.len() && !chars[end].is_whitespace() {
            end += 1;
        }
        let mut start = i;
        i = end;
        while start < end && OPENERS.contains(&chars[start]) {
            start += 1;
        }
        while end > start && CLOSERS.contains(&chars[end - 1]) {
            end -= 1;
        }
        if start == end {
            continue;
        }
        let text: String = chars[start..end].iter().collect();
        if text.contains("://") && !text.starts_with("file://") {
            continue;
        }
        out.push(Candidate { start, end, text });
    }
    out
}

/// `path:42` and `path:42:7` → `path`, as compilers and `grep -n` print
/// them. A drive letter's colon is never a position: `C:\x.rs:3` → `C:\x.rs`.
fn strip_position(text: &str) -> &str {
    let mut s = text.trim_end_matches(':');
    for _ in 0..2 {
        let Some(colon) = s.rfind(':') else { break };
        let digits = &s[colon + 1..];
        let is_drive = colon == 1 && s.as_bytes()[0].is_ascii_alphabetic();
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) || is_drive {
            break;
        }
        s = &s[..colon];
    }
    s
}

fn kind(text: &str) -> Kind {
    let b = text.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\');
    if text.starts_with('/') || drive {
        Kind::Absolute
    } else if text == "~" || text.starts_with("~/") || text.starts_with(r"~\") {
        Kind::Home
    } else {
        // `~user` included: someone else's home is not worth a lookup.
        Kind::Relative
    }
}

/// The path a `file://` URI names, if it is on this computer: no host,
/// `localhost`, or `local_host` (`ls --hyperlink` writes the machine's
/// name). `file:///C:/x` is `C:/x`. Another host is another computer.
pub fn file_uri_path(uri: &str, local_host: Option<&str>) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let slash = rest.find('/')?;
    let host = &rest[..slash];
    let local = host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || local_host.is_some_and(|h| host.eq_ignore_ascii_case(h));
    if !local {
        return None;
    }
    let path = crate::osc::percent_decode(&rest[slash..]);
    let b = path.as_bytes();
    if b.len() >= 3 && b[1].is_ascii_alphabetic() && b[2] == b':' {
        return Some(path[1..].to_string());
    }
    Some(path)
}

/// The existing path `text` names, taken against `cwd` when relative and
/// `home` for `~`. Never canonicalized: the path shown is the one the
/// person's output named, minus its `./`.
pub fn resolve(text: &str, cwd: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let text = strip_position(text);
    let owned;
    let text = if text.starts_with("file://") {
        owned = file_uri_path(text, local_host().as_deref())?;
        owned.as_str()
    } else {
        text
    };
    // Two separators lead a UNC or device path (`\\host\share`,
    // `//host/share`, `\\?\`, `\\.\`). On Windows, merely stat-ing one
    // connects to a host the terminal output chose, sending it the person's
    // NTLM hash — on a hover. No such path is ever looked up.
    if text.starts_with(['/', '\\']) && text[1..].starts_with(['/', '\\']) {
        return None;
    }
    let joined = match kind(text) {
        Kind::Absolute => PathBuf::from(text),
        Kind::Home => {
            let rest = text[1..].trim_start_matches(['/', '\\']);
            home?.join(rest)
        }
        Kind::Relative => cwd?.join(text),
    };
    // A form this OS does not root (`C:\x` on macOS, `/x` on Windows) would
    // otherwise be looked up against the app's own working directory.
    if !joined.is_absolute() {
        return None;
    }
    // Collecting the components drops the `.` ones: `cwd/./src` → `cwd/src`.
    let path: PathBuf = joined.components().collect();
    std::fs::metadata(&path).ok()?;
    Some(path)
}

/// The candidates of `line` that exist.
pub fn links_in_line(line: &str, cwd: Option<&Path>, home: Option<&Path>) -> Vec<Link> {
    find_in_line(line)
        .into_iter()
        .filter_map(|c| {
            let path = resolve(&c.text, cwd, home)?;
            Some(Link { start: c.start, end: c.end, path: path.to_string_lossy().into_owned() })
        })
        .collect()
}

/// What a click on `path` does. Terminal output is untrusted, so a file is
/// only ever revealed, never opened: opening a `.sh`, `.command` or `.exe`
/// would run it. A folder opens, except one with an extension, which is
/// how a macOS bundle (`Foo.app`) looks — opening that launches it.
/// Revealing a plain `v1.2` folder instead costs nothing.
///
/// Decided on the real path, not the name printed: a cloned repository's
/// `docs -> Evil.app` has no extension of its own, yet opening it would
/// launch the app it points to.
pub fn reveal_or_open(path: &Path) -> Action {
    let Ok(real) = std::fs::canonicalize(path) else { return Action::Reveal };
    if real.is_dir() && real.extension().is_none() {
        Action::OpenFolder
    } else {
        Action::Reveal
    }
}

/// This computer's name, as `ls --hyperlink` writes it into a URI.
fn local_host() -> Option<String> {
    #[cfg(unix)]
    {
        let mut buf = [0u8; 256];
        // SAFETY: the buffer outlives the call and its length is passed.
        let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
        if rc != 0 {
            return None;
        }
        let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Some(String::from_utf8_lossy(&buf[..len]).into_owned())
    }
    #[cfg(not(unix))]
    {
        std::env::var("COMPUTERNAME").ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(line: &str) -> Vec<String> {
        find_in_line(line).into_iter().map(|c| c.text).collect()
    }

    #[test]
    fn words_lose_their_quotes_brackets_and_trailing_punctuation() {
        assert_eq!(
            texts(r#"see "src/main.rs", (docs/a.md) [x] `b.txt`; end."#),
            ["see", "src/main.rs", "docs/a.md", "x", "b.txt", "end"]
        );
        assert_eq!(texts("  …  ()  "), ["…"]);
    }

    #[test]
    fn positions_count_chars_not_bytes() {
        let line = "élan → ./src/lib.rs:4";
        let c = &find_in_line(line)[2];
        assert_eq!(c.text, "./src/lib.rs:4");
        assert_eq!((c.start, c.end), (7, 21));
        let chars: Vec<char> = line.chars().collect();
        assert_eq!(chars[c.start..c.end].iter().collect::<String>(), c.text);
    }

    #[test]
    fn web_urls_are_not_candidates_but_file_uris_are() {
        assert_eq!(
            texts("http://a.b/x https://c.d file:///tmp/x"),
            ["file:///tmp/x"]
        );
    }

    #[test]
    fn positions_are_stripped() {
        assert_eq!(strip_position("src/a.rs:42"), "src/a.rs");
        assert_eq!(strip_position("src/a.rs:42:7"), "src/a.rs");
        assert_eq!(strip_position("src/a.rs:42:7:"), "src/a.rs");
        assert_eq!(strip_position("src/a.rs:"), "src/a.rs");
        assert_eq!(strip_position("a:b"), "a:b");
    }

    #[test]
    fn a_drive_letter_is_not_a_position() {
        assert_eq!(strip_position(r"C:\x\y.rs:12:3"), r"C:\x\y.rs");
        assert_eq!(strip_position(r"C:\x\y.rs"), r"C:\x\y.rs");
        assert_eq!(strip_position("C:/x"), "C:/x");
        assert_eq!(strip_position("C:/x:9"), "C:/x");
    }

    #[test]
    fn kinds() {
        for abs in ["/usr/bin", r"C:\x", "C:/x", "d:\\"] {
            assert_eq!(kind(abs), Kind::Absolute, "{abs}");
        }
        for home in ["~", "~/notes", r"~\notes"] {
            assert_eq!(kind(home), Kind::Home, "{home}");
        }
        for rel in ["./x", "../x", "x/y", "Cargo.toml", "~bob/x", "C:"] {
            assert_eq!(kind(rel), Kind::Relative, "{rel}");
        }
    }

    #[test]
    fn file_uris_on_this_computer() {
        assert_eq!(file_uri_path("file:///Users/x", None).as_deref(), Some("/Users/x"));
        assert_eq!(file_uri_path("file://localhost/a/b", None).as_deref(), Some("/a/b"));
        assert_eq!(file_uri_path("file://LocalHost/a", None).as_deref(), Some("/a"));
        assert_eq!(file_uri_path("file://mac.local/a", Some("mac.local")).as_deref(), Some("/a"));
        assert_eq!(file_uri_path("file:///a%20b/%C3%A9", None).as_deref(), Some("/a b/é"));
        assert_eq!(file_uri_path("file:///C:/x/y", None).as_deref(), Some("C:/x/y"));
        assert_eq!(file_uri_path("file:///%e2x", None).as_deref(), Some("/\u{fffd}x"));
        assert_eq!(file_uri_path("file:///%é", None).as_deref(), Some("/%é"), "no panic mid-char");
    }

    #[test]
    fn file_uris_on_another_computer_are_not_paths() {
        assert_eq!(file_uri_path("file://other/a", Some("mac.local")), None);
        assert_eq!(file_uri_path("file://other/a", None), None);
        assert_eq!(file_uri_path("file://", None), None);
        assert_eq!(file_uri_path("/a", None), None);
    }

    /// A fresh directory with `home/notes.md`, `work/src/main.rs` and
    /// `work/Foo.app/`.
    fn fixture(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("term-paths-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir_all(root.join("work/src")).unwrap();
        std::fs::create_dir_all(root.join("work/Foo.app")).unwrap();
        std::fs::write(root.join("home/notes.md"), "").unwrap();
        std::fs::write(root.join("work/src/main.rs"), "").unwrap();
        root
    }

    #[test]
    fn resolves_what_exists() {
        let root = fixture("resolve");
        let (home, work) = (root.join("home"), root.join("work"));
        let main = work.join("src/main.rs");
        let (cwd, home_dir) = (Some(work.as_path()), Some(home.as_path()));

        let abs = format!("{}:12:3", main.display());
        assert_eq!(resolve(&abs, None, None), Some(main.clone()));
        assert_eq!(resolve("src/main.rs:4", cwd, None), Some(main.clone()));
        assert_eq!(resolve("./src/main.rs", cwd, None), Some(main.clone()));
        assert_eq!(resolve("src", cwd, None), Some(work.join("src")));
        assert_eq!(resolve("~/notes.md", None, home_dir), Some(home.join("notes.md")));
        assert_eq!(resolve("~", None, home_dir), Some(home.clone()));
        #[cfg(unix)]
        assert_eq!(resolve(&format!("file://{}", main.display()), None, None), Some(main.clone()));

        assert_eq!(resolve("src/missing.rs", cwd, None), None);
        assert_eq!(resolve("src/main.rs", None, None), None, "relative needs a cwd");
        assert_eq!(resolve("~/notes.md", None, None), None, "~ needs a home");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unc_and_device_paths_are_never_looked_up() {
        for text in [r"\\evil-host\share\x", "//evil-host/share/x", "file:////evil-host/share/x", r"\\?\C:\x", r"\\.\pipe\x", r"/\evil-host\x"] {
            assert_eq!(resolve(text, None, None), None, "{text}");
        }
    }

    #[test]
    fn links_are_the_candidates_that_exist() {
        let root = fixture("links");
        let work = root.join("work");
        let links = links_in_line("error: src/main.rs:3:1 and nope.rs", Some(&work), None);
        assert_eq!(
            links,
            [Link { start: 7, end: 22, path: work.join("src").join("main.rs").to_string_lossy().into_owned() }]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_or_a_bundle_is_revealed_and_a_folder_opened() {
        let root = fixture("action");
        let work = root.join("work");
        assert_eq!(reveal_or_open(&work.join("src/main.rs")), Action::Reveal);
        assert_eq!(reveal_or_open(&work.join("src")), Action::OpenFolder);
        assert_eq!(reveal_or_open(&work.join("Foo.app")), Action::Reveal);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(work.join("Foo.app"), work.join("docs")).unwrap();
            std::os::unix::fs::symlink(work.join("src"), work.join("code")).unwrap();
            assert_eq!(reveal_or_open(&work.join("docs")), Action::Reveal, "a link to a bundle");
            assert_eq!(reveal_or_open(&work.join("code")), Action::OpenFolder, "a link to a folder");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
