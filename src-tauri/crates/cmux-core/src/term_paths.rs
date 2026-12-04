//! The paths in terminal output that a click can show: `ls`'s
//! bare names, a compiler's `src/main.rs:42:7`, `~/notes`, `C:\x\y.rs`,
//! `file:///…`. Only one that exists on this computer is a link.
//!
//! Everything but the final existence check is pure and the same on every
//! platform, so the Windows forms are tested on macOS too.

use std::path::{Path, PathBuf};

use cmux_protocol::MarkdownClick;

/// A word of a line that could be a path, before anyone looks on disk.
/// `start` and `end` count chars (Unicode scalars), `end` exclusive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// What a click on a link does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Show it selected in its folder.
    Reveal,
    /// Open the folder itself.
    OpenFolder,
    /// Show the Markdown file in a Markdown pane.
    ViewMarkdown,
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

/// A row of the terminal, as the page reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The row's text, trailing blanks trimmed.
    pub text: String,
    /// It continues the row before it: xterm wrapped the line there.
    pub wrapped: bool,
    /// Blank cells between the row's last non-blank cell and the right
    /// edge: 0 when its text runs to the edge.
    pub gap: usize,
}

/// A cell of the rows: `col` counts chars of that row's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub row: usize,
    pub col: usize,
}

/// A link that may cover several rows: from `start` to `last`, inclusive.
/// `text` is the word as printed, its rows joined, and `path` what it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowLink {
    pub start: Pos,
    pub last: Pos,
    pub text: String,
    pub path: String,
}

/// The rows xterm wrapped into one line, joined, each char with the cell it
/// came from. A space stands for the blanks a wrapped row ended in, and has
/// no cell.
struct Logical {
    chars: Vec<char>,
    at: Vec<Option<Pos>>,
    gap: usize,
}

fn logical_lines(rows: &[Row]) -> Vec<Logical> {
    let mut out: Vec<Logical> = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        match out.last_mut() {
            Some(line) if row.wrapped => {
                if line.gap > 0 {
                    line.chars.push(' ');
                    line.at.push(None);
                }
            }
            _ => out.push(Logical { chars: Vec::new(), at: Vec::new(), gap: 0 }),
        }
        let line = out.last_mut().expect("pushed above");
        for (col, ch) in row.text.chars().enumerate() {
            line.chars.push(ch);
            line.at.push(Some(Pos { row: r, col }));
        }
        line.gap = row.gap;
    }
    out
}

/// The span of the first and the last whitespace-separated word of `chars`.
fn first_word(chars: &[char]) -> Option<(usize, usize)> {
    let start = chars.iter().position(|c| !c.is_whitespace())?;
    let end = chars[start..].iter().position(|c| c.is_whitespace()).map_or(chars.len(), |n| start + n);
    Some((start, end))
}

fn last_word(chars: &[char]) -> Option<(usize, usize)> {
    let end = chars.iter().rposition(|c| !c.is_whitespace())? + 1;
    let start = chars[..end].iter().rposition(|c| c.is_whitespace()).map_or(0, |n| n + 1);
    Some((start, end))
}

/// The paths in `rows` that exist. A line xterm wrapped is read whole, so
/// a path cut by the wrap is one link over the rows. And an agent's TUI
/// breaks a long word itself, with a real newline and the next line
/// indented: a word at the right edge that names nothing is joined with
/// the next line's first word, and the two are one link if the join exists.
pub fn links_in_rows(rows: &[Row], cwd: Option<&Path>, home: Option<&Path>) -> Vec<RowLink> {
    links_in_rows_with(rows, |text| resolve(text, cwd, home).map(|p| p.to_string_lossy().into_owned()))
}

/// [`links_in_rows`] with the disk check given, so the Windows forms are
/// tested on every platform.
fn links_in_rows_with(rows: &[Row], resolve: impl Fn(&str) -> Option<String>) -> Vec<RowLink> {
    // A word a TUI broke is at most a few cells short of the edge.
    const EDGE: usize = 2;
    let lines = logical_lines(rows);
    // Per line, where its last word starts and its first word ends, when a
    // join took them.
    let mut head = vec![None; lines.len()];
    let mut tail = vec![None; lines.len()];
    let mut out = Vec::new();
    for i in 1..lines.len() {
        let (a, b) = (&lines[i - 1], &lines[i]);
        if a.gap > EDGE {
            continue;
        }
        let (Some((s, e)), Some((s2, e2))) = (last_word(&a.chars), first_word(&b.chars)) else { continue };
        // A word that ended the previous join is not joined again.
        if tail[i - 1].is_some_and(|t| t > s) {
            continue;
        }
        let alone: String = a.chars[s..e].iter().collect();
        if find_in_line(&alone).iter().any(|c| resolve(&c.text).is_some()) {
            continue;
        }
        // Joined raw: a `.` cut mid-path is not a closer.
        let joined: String = a.chars[s..e].iter().chain(&b.chars[s2..e2]).collect();
        let at: Vec<Option<Pos>> = a.at[s..e].iter().chain(&b.at[s2..e2]).copied().collect();
        let Some(c) = find_in_line(&joined).into_iter().next() else { continue };
        let Some(path) = resolve(&c.text) else { continue };
        let (Some(start), Some(last)) = (at[c.start], at[c.end - 1]) else { continue };
        head[i - 1] = Some(s);
        tail[i] = Some(e2);
        out.push(RowLink { start, last, text: c.text, path });
    }
    for (i, line) in lines.iter().enumerate() {
        let text: String = line.chars.iter().collect();
        for c in find_in_line(&text) {
            let joined = head[i].is_some_and(|s| c.end > s) || tail[i].is_some_and(|e| c.start < e);
            if joined {
                continue;
            }
            let (Some(start), Some(last)) = (line.at[c.start], line.at[c.end - 1]) else { continue };
            let Some(path) = resolve(&c.text) else { continue };
            out.push(RowLink { start, last, text: c.text, path });
        }
    }
    out.sort_by_key(|l| l.start);
    out
}

/// What a click on `path` does. Terminal output is untrusted, so a file is
/// never opened by the system: opening a `.sh`, `.command` or `.exe` would
/// run it. A file is revealed — or, with `markdown` set to view, a Markdown
/// file is shown in a Markdown pane, which is as safe: that pane only
/// renders the file as typed blocks, and nothing in it runs. A folder
/// opens, except one with an extension, which is how a macOS bundle
/// (`Foo.app`) looks — opening that launches it. Revealing a plain `v1.2`
/// folder instead costs nothing.
///
/// Decided on the real path, not the name printed: a cloned repository's
/// `docs -> Evil.app` has no extension of its own, yet opening it would
/// launch the app it points to; a `notes.md -> evil.sh` is a script, and a
/// plain name linked to a `.md` file is Markdown.
pub fn click_action(path: &Path, markdown: MarkdownClick) -> Action {
    let Ok(real) = std::fs::canonicalize(path) else { return Action::Reveal };
    if real.is_dir() && real.extension().is_none() {
        Action::OpenFolder
    } else if markdown == MarkdownClick::View && real.is_file() && crate::notes::is_markdown(&real) {
        Action::ViewMarkdown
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

    fn row(text: &str, wrapped: bool, gap: usize) -> Row {
        Row { text: text.to_string(), wrapped, gap }
    }

    fn at(row: usize, col: usize) -> Pos {
        Pos { row, col }
    }

    fn link_texts(links: &[RowLink]) -> Vec<&str> {
        links.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn links_are_the_candidates_that_exist() {
        let root = fixture("links");
        let work = root.join("work");
        let links = links_in_rows(&[row("error: src/main.rs:3:1 and nope.rs", false, 0)], Some(&work), None);
        assert_eq!(
            links,
            [RowLink {
                start: at(0, 7),
                last: at(0, 21),
                text: "src/main.rs:3:1".into(),
                path: work.join("src").join("main.rs").to_string_lossy().into_owned()
            }]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_path_xterm_wrapped_mid_word_is_one_link_over_both_rows() {
        let root = fixture("soft");
        let main = root.join("work").join("src").join("main.rs").to_string_lossy().into_owned();
        let (left, right) = main.split_at(10);
        let rows = [row(&format!("see {left}"), false, 0), row(&format!("{right} ok"), true, 20)];
        let links = links_in_rows(&rows, None, None);
        assert_eq!(
            links,
            [RowLink { start: at(0, 4), last: at(1, right.chars().count() - 1), text: main.clone(), path: main.clone() }]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_wrapped_row_that_ended_in_blanks_does_not_join_two_words() {
        let root = fixture("soft-gap");
        let work = root.join("work");
        let rows = [row("src/main", false, 1), row(".rs", true, 30)];
        assert_eq!(links_in_rows(&rows, Some(&work), None), []);
        let rows = [row("x src", false, 3), row("main.rs", true, 30)];
        let links = links_in_rows(&rows, Some(&work), None);
        assert_eq!(link_texts(&links), ["src"]);
        assert_eq!((links[0].start, links[0].last), (at(0, 2), at(0, 4)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_path_an_agent_broke_and_indented_is_one_link() {
        let root = fixture("hard");
        let file = root.join("work").join("shell-preview.html");
        std::fs::write(&file, "").unwrap();
        let full = file.to_string_lossy().into_owned();
        let cut = full.len() - "ew.html".len();
        let rows = [row(&format!("  {}", &full[..cut]), false, 0), row("  ew.html", false, 40)];
        let links = links_in_rows(&rows, Some(&root.join("work")), None);
        assert_eq!(
            links,
            [RowLink { start: at(0, 2), last: at(1, 8), text: full.clone(), path: full.clone() }]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_broken_word_joins_up_to_two_cells_from_the_edge() {
        let root = fixture("hard-gap");
        let work = root.join("work");
        for gap in [1, 2] {
            let rows = [row("see src/ma", false, gap), row("    in.rs:3", false, 40)];
            assert_eq!(link_texts(&links_in_rows(&rows, Some(&work), None)), ["src/main.rs:3"], "gap {gap}");
        }
        let rows = [row("see src/ma", false, 3), row("    in.rs:3", false, 40)];
        assert_eq!(links_in_rows(&rows, Some(&work), None), []);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_dot_cut_mid_path_is_kept_in_the_join() {
        let root = fixture("hard-dot");
        let work = root.join("work");
        let rows = [row("see src/main.", false, 0), row("  rs:3", false, 40)];
        let links = links_in_rows(&rows, Some(&work), None);
        assert_eq!(link_texts(&links), ["src/main.rs:3"]);
        assert_eq!((links[0].start, links[0].last), (at(0, 4), at(1, 5)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn words_whose_join_names_nothing_stay_apart() {
        let root = fixture("unrelated");
        let work = root.join("work");
        let rows = [row("look at nope", false, 0), row("src/main.rs is it", false, 20)];
        let links = links_in_rows(&rows, Some(&work), None);
        assert_eq!(link_texts(&links), ["src/main.rs"]);
        assert_eq!((links[0].start, links[0].last), (at(1, 0), at(1, 10)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_word_at_the_edge_that_exists_is_not_joined() {
        let root = fixture("edge-exists");
        let work = root.join("work");
        // `src` + `/main.rs` exists, but `src` is a link of its own.
        let rows = [row("cd src", false, 0), row("/main.rs", false, 20)];
        let links = links_in_rows(&rows, Some(&work), None);
        assert_eq!(link_texts(&links), ["src"]);
        assert_eq!((links[0].start, links[0].last), (at(0, 3), at(0, 5)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_windows_path_an_agent_broke_is_joined() {
        let full = r"C:\Users\marti\AppData\Local\Temp\claude\scratchpad\shell-preview.html";
        let exists = |text: &str| (text == full).then(|| text.to_string());
        let cut = full.len() - "ew.html".len();
        let rows = [row(&format!("    {}", &full[..cut]), false, 0), row("    ew.html", false, 60)];
        assert_eq!(
            links_in_rows_with(&rows, exists),
            [RowLink { start: at(0, 4), last: at(1, 10), text: full.to_string(), path: full.to_string() }]
        );
    }

    #[test]
    fn a_join_spans_two_lines_at_most() {
        let exists = |text: &str| matches!(text, "ab" | "bc").then(|| text.to_string());
        let rows = [row("a", false, 0), row("b", false, 0), row("c", false, 0)];
        assert_eq!(link_texts(&links_in_rows_with(&rows, exists)), ["ab"]);
    }

    #[test]
    fn a_file_or_a_bundle_is_revealed_and_a_folder_opened() {
        let root = fixture("action");
        let work = root.join("work");
        for markdown in [MarkdownClick::Reveal, MarkdownClick::View] {
            assert_eq!(click_action(&work.join("src/main.rs"), markdown), Action::Reveal);
            assert_eq!(click_action(&work.join("src"), markdown), Action::OpenFolder);
            assert_eq!(click_action(&work.join("Foo.app"), markdown), Action::Reveal);
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(work.join("Foo.app"), work.join("docs")).unwrap();
            std::os::unix::fs::symlink(work.join("src"), work.join("code")).unwrap();
            let click = |name: &str| click_action(&work.join(name), MarkdownClick::Reveal);
            assert_eq!(click("docs"), Action::Reveal, "a link to a bundle");
            assert_eq!(click("code"), Action::OpenFolder, "a link to a folder");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_markdown_file_is_viewed_only_when_markdown_click_says_view() {
        let root = fixture("markdown");
        let work = root.join("work");
        for name in ["README.md", "notes.markdown", "LOUD.MD", "Mixed.Markdown"] {
            std::fs::write(work.join(name), "# x\n").unwrap();
            assert_eq!(click_action(&work.join(name), MarkdownClick::View), Action::ViewMarkdown, "{name}");
            assert_eq!(click_action(&work.join(name), MarkdownClick::Reveal), Action::Reveal, "{name}");
        }
        std::fs::write(work.join("notes.txt"), "").unwrap();
        assert_eq!(click_action(&work.join("notes.txt"), MarkdownClick::View), Action::Reveal);
        // A folder named like Markdown is a folder with an extension.
        std::fs::create_dir(work.join("x.md")).unwrap();
        assert_eq!(click_action(&work.join("x.md"), MarkdownClick::View), Action::Reveal);
        #[cfg(unix)]
        {
            std::fs::write(work.join("script.sh"), "").unwrap();
            std::os::unix::fs::symlink(work.join("script.sh"), work.join("notes.md")).unwrap();
            std::os::unix::fs::symlink(work.join("README.md"), work.join("plain-name")).unwrap();
            let click = |name: &str| click_action(&work.join(name), MarkdownClick::View);
            assert_eq!(click("notes.md"), Action::Reveal, "a .md link to a script");
            assert_eq!(click("plain-name"), Action::ViewMarkdown, "a link to a .md file");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
