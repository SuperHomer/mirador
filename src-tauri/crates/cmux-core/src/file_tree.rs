//! The files a file tree pane shows: a repository's, with git's status on
//! each, or a plain directory's outside one.
//!
//! The tree is built here rather than in the component that draws it, so
//! that its order, its markers and its cap are tested.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use cmux_protocol::{FileIconKind, FileTree, FileTreeInfo, FileTreeNode};

/// Files and directories together. A repository past it is one whose tree
/// nobody browses whole; a plain directory past it is likely `~`, whose
/// walk would otherwise not end.
pub const MAX_ENTRIES: usize = 5000;

/// The directory a tree for a pane in `dir` shows: its repository's root,
/// or `dir` itself outside one.
pub fn tree_root(dir: &Path) -> PathBuf {
    crate::git::find_repo_root(&dir.to_string_lossy()).unwrap_or_else(|| dir.to_path_buf())
}

/// The tree under `root`. In a repository, what git tracks or would track
/// (never what `.gitignore` leaves out, which keeps `node_modules` and
/// `target` from burying the rest), a tracked file deleted from disk
/// included. Outside one, every entry not hidden by a leading dot.
pub fn list(root: &Path) -> Result<FileTree, String> {
    let repo = root.join(".git").exists();
    let mut tree = Builder::default();
    if repo {
        let (paths, statuses) = repo_paths(root, None)?;
        // Shallowest first, so that a tree cut at the cap still has every
        // top-level entry, as the walk below does.
        let mut paths: Vec<String> = paths.into_iter().collect();
        paths.sort_by_key(|p| (p.trim_end_matches('/').matches('/').count(), p.clone()));
        for path in paths {
            let status = statuses.get(&path).cloned();
            // A repository inside this one, untracked, is named with a
            // trailing slash and never listed into.
            let (path, is_dir) = match path.strip_suffix('/') {
                Some(dir) => (dir, true),
                None => (path.as_str(), false),
            };
            if !tree.insert(path, is_dir, status) {
                break;
            }
        }
    } else {
        walk(root, &mut tree)?;
    }
    Ok(FileTree {
        root: root.to_string_lossy().into_owned(),
        repo,
        truncated: tree.truncated,
        nodes: tree.root.into_nodes(""),
    })
}

/// What git tracks or would track in the repository at `root`, and the
/// status of what is changed; with `dir`, only what is in that directory of
/// it. A repository inside this one, untracked, ends in a slash.
fn repo_paths(root: &Path, dir: Option<&str>) -> Result<(BTreeSet<String>, BTreeMap<String, Status>), String> {
    let mut changed = statuses(root, dir)?;
    if let Some(dir) = dir {
        // Asked about one directory, git calls a file moved out of it
        // deleted there. The tree has it only where it went, and only the
        // whole repository's status tells the two apart.
        if changed.values().any(|s| s.status == "deleted") {
            changed = statuses(root, None)?;
            changed.retain(|path, _| Path::new(path).starts_with(dir));
        }
    }
    let mut paths: BTreeSet<String> =
        git_z(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"], dir)?
            .split('\0')
            .filter(|p| !p.is_empty())
            .map(String::from)
            .collect();
    // A deletion already staged has left the index, and so ls-files.
    paths.extend(changed.keys().cloned());
    Ok((paths, changed))
}

/// What there is to say of the row `rel` of the tree under `root`. The
/// directory it is in must be under `root` once links are followed, but the
/// row itself may be a link leading out: only the link is read, never what
/// it points at.
pub fn info(root: &Path, rel: &str) -> Result<FileTreeInfo, String> {
    check_relative(rel)?;
    let path = root.join(rel);
    let real_root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
    // A deleted file's directory may be gone with it: the nearest left.
    let parent = path.ancestors().skip(1).find_map(|p| p.canonicalize().ok());
    if !parent.is_some_and(|p| p.starts_with(&real_root)) {
        return Err(format!("{rel} leads outside the tree"));
    }
    let repo = root.join(".git").exists();
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let type_name = file_type(name, false).1.to_string();

    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) => {
            let gone = matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory);
            if !gone || !repo {
                return Err(format!("{rel}: {e}"));
            }
            let (paths, statuses) = repo_paths(root, Some(rel))?;
            if statuses.get(rel).is_some_and(|s| s.status == "deleted") {
                let (additions, deletions) = changed_lines(root, rel).unzip();
                return Ok(FileTreeInfo { type_name, additions, deletions, ..Default::default() });
            }
            // A directory whose every file is deleted is still a row.
            if paths.iter().any(|p| Path::new(p).starts_with(rel)) {
                return directory_info(root, rel, repo);
            }
            return Err(format!("{rel}: {e}"));
        }
    };
    if meta.is_dir() {
        return directory_info(root, rel, repo);
    }

    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    if meta.is_symlink() {
        // The diff of an untracked file reads it, and so what a link
        // points at; of a tracked link, git compares the link itself. Asked
        // for `rel`, git also names what it tracked under it, when the link
        // has taken a directory's place.
        let tracked = repo && git_z(root, &["ls-files", "-z", "--cached"], Some(rel))?.split('\0').any(|p| p == rel);
        let (additions, deletions) = tracked.then(|| changed_lines(root, rel)).flatten().unzip();
        return Ok(FileTreeInfo {
            type_name: "Symbolic link".into(),
            modified,
            target: path.read_link().ok().map(|t| t.to_string_lossy().into_owned()),
            additions,
            deletions,
            ..Default::default()
        });
    }
    let (additions, deletions) = repo.then(|| changed_lines(root, rel)).flatten().unzip();
    Ok(FileTreeInfo {
        type_name,
        size: Some(meta.len()),
        modified,
        executable: is_executable(&meta),
        additions,
        deletions,
        ..Default::default()
    })
}

/// The lines added to and removed from `rel`, as the diff pane its row
/// opens counts them. `None` without a diff (no commit yet included), and
/// for one that has no count: a binary file, or an untracked one too large
/// to be read.
fn changed_lines(root: &Path, rel: &str) -> Option<(u32, u32)> {
    let files = crate::diff::load(root, crate::diff::WORKTREE, Some(rel)).ok()?.files;
    let uncounted = files.iter().any(|f| f.binary || (f.truncated && f.additions + f.deletions == 0));
    if files.is_empty() || uncounted {
        return None;
    }
    Some((files.iter().map(|f| f.additions).sum(), files.iter().map(|f| f.deletions).sum()))
}

/// Counted from what the tree lists, not from the disk, where
/// `node_modules` is too; and afresh, since a tree cut at its cap has only
/// some of it.
fn directory_info(root: &Path, rel: &str, repo: bool) -> Result<FileTreeInfo, String> {
    let info = FileTreeInfo { type_name: file_type(rel, true).1.into(), ..Default::default() };
    if !repo {
        let entries = read_dir(&root.join(rel)).map_err(|e| format!("{rel}: {e}"))?;
        let folders = entries.iter().filter(|(_, _, is_dir)| *is_dir).count();
        return Ok(FileTreeInfo { files: Some(entries.len() - folders), folders: Some(folders), ..info });
    }
    let (paths, statuses) = repo_paths(root, Some(rel))?;
    let prefix = format!("{rel}/");
    // A repository of its own, or a submodule, is listed itself and nothing
    // in it: what it holds is not known, which is not none.
    if paths.contains(rel) || paths.contains(&prefix) {
        return Ok(info);
    }
    let (mut files, mut folders) = (0, BTreeSet::new());
    for inside in paths.iter().filter_map(|p| p.strip_prefix(&prefix)) {
        match inside.split_once('/') {
            Some((folder, _)) => _ = folders.insert(folder),
            None => files += 1,
        }
    }
    Ok(FileTreeInfo { files: Some(files), folders: Some(folders.len()), changed: Some(statuses.len()), ..info })
}

#[cfg(unix)]
fn is_executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_: &std::fs::Metadata) -> bool {
    false
}

/// The file at `rel` under `root`, for an action on a row of the tree.
/// `rel` comes from the page, so it is checked rather than trusted: it
/// must be relative, with no `..` (nor anything else but names), and must
/// still be under `root` once links are followed — a tracked symlink to
/// `/etc` is a row, but not a way out.
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf, String> {
    check_relative(rel)?;
    let joined = root.join(rel);
    let real = joined.canonicalize().map_err(|e| format!("{rel}: {e}"))?;
    let real_root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
    if !real.starts_with(&real_root) {
        return Err(format!("{rel} leads outside the tree"));
    }
    Ok(joined)
}

/// Whether `rel` is a path down from a root and nothing else: relative,
/// made only of names — no `..`, no `.`, no drive. Enough on its own for
/// a path that only reaches git as a literal pathspec, which git never
/// follows through a link, and which may name a file deleted from disk.
pub fn check_relative(rel: &str) -> Result<(), String> {
    let normal = Path::new(rel).components().all(|c| matches!(c, std::path::Component::Normal(_)));
    if rel.is_empty() || !normal {
        return Err(format!("not a path inside the tree: {rel}"));
    }
    Ok(())
}

/// `path` as one down from `root`, `/`-separated, for a diff of that one
/// file: an absolute path (the CLI's, resolved where it ran) must be under
/// `root`, a relative one is taken as relative to it already. The file may
/// be deleted, so an absolute path is compared as written first, then with
/// links resolved on both sides — through its directory when the file
/// itself is gone (`/var` is `/private/var` on macOS).
pub fn relative_to(root: &Path, path: &str) -> Result<String, String> {
    let given = Path::new(path);
    let under = if given.is_absolute() {
        let real = |p: &Path| {
            p.canonicalize().ok().or_else(|| {
                let dir = p.parent()?.canonicalize().ok()?;
                Some(dir.join(p.file_name()?))
            })
        };
        let under = given.strip_prefix(root).map(Path::to_path_buf).ok().or_else(|| {
            let (path, root) = (real(given)?, root.canonicalize().ok()?);
            path.strip_prefix(&root).map(Path::to_path_buf).ok()
        });
        under.ok_or_else(|| format!("{path} is not in {}", root.display()))?
    } else {
        check_relative(path)?;
        given.to_path_buf()
    };
    // `/` whichever way it came: `src\a.txt` from a Windows client too.
    let rel = under.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
    check_relative(&rel)?;
    Ok(rel)
}

/// Each type of file: what it is drawn as, its name in words, the whole
/// names that make one, then the extensions, all in lower case.
const FILE_TYPES: &[(FileIconKind, &str, &[&str], &[&str])] = {
    use FileIconKind::*;
    &[
        (Lock, "Lock file", &["package-lock.json", "npm-shrinkwrap.json", "pnpm-lock.yaml", "go.sum"], &["lock", "lockb"]),
        (
            Package,
            "Package manifest",
            &[
                "package.json", "cargo.toml", "pyproject.toml", "requirements.txt", "pipfile", "go.mod", "gemfile",
                "composer.json", "pom.xml", "build.gradle", "build.gradle.kts", "package.swift",
            ],
            &["gemspec", "csproj"],
        ),
        (
            Docker,
            "Docker file",
            &[
                "dockerfile", "containerfile", ".dockerignore", "docker-compose.yml", "docker-compose.yaml",
                "compose.yml", "compose.yaml",
            ],
            &["dockerfile"],
        ),
        (Make, "Build file", &["makefile", "gnumakefile", "justfile", "rakefile", "cmakelists.txt"], &["mk", "cmake"]),
        (Config, CONFIGURATION, &["tsconfig.json"], &["ini", "cfg", "conf", "config", "properties", "env", "plist"]),
        (
            Text,
            "Text",
            &["license", "licence", "copying", "readme", "authors", "notice", "changelog"],
            &["txt", "log", "rst", "adoc", "tex"],
        ),
        (Text, "PDF document", &[], &["pdf"]),
        (Rust, "Rust source", &[], &["rs"]),
        (JavaScript, "JavaScript source", &[], &["js", "mjs", "cjs", "jsx"]),
        (JavaScript, "TypeScript source", &[], &["ts", "mts", "cts", "tsx"]),
        (Python, "Python source", &[], &["py", "pyi", "pyw"]),
        (Python, "Jupyter notebook", &[], &["ipynb"]),
        (C, "C source", &[], &["c"]),
        (C, "C or C++ header", &[], &["h", "hh", "hpp", "hxx"]),
        (C, "C++ source", &[], &["cc", "cpp", "cxx"]),
        (C, "Objective-C source", &[], &["m", "mm"]),
        (Code, "Go source", &[], &["go"]),
        (Code, "Java source", &[], &["java"]),
        (Code, "Kotlin source", &[], &["kt", "kts"]),
        (Code, "C# source", &[], &["cs"]),
        (Code, "Ruby source", &[], &["rb"]),
        (Code, "PHP source", &[], &["php"]),
        (Code, "Swift source", &[], &["swift"]),
        (Code, "SQL", &[], &["sql"]),
        (Code, "Patch", &[], &["patch", "diff"]),
        (
            Code,
            "Source code",
            &[],
            &[
                "scala", "groovy", "gradle", "clj", "fs", "vb", "dart", "lua", "pl", "r", "jl", "zig", "nim", "hs",
                "ml", "ex", "exs", "erl", "elm", "sol", "asm", "s", "graphql", "proto", "tf", "nix", "vim", "el",
            ],
        ),
        (Shell, "Shell script", &[], &["sh", "bash", "zsh", "fish"]),
        (Shell, "PowerShell script", &[], &["ps1", "psm1"]),
        (Shell, "Batch script", &[], &["bat", "cmd"]),
        (Web, "HTML", &[], &["html", "htm"]),
        (Web, "Style sheet", &[], &["css", "scss", "sass", "less"]),
        (Web, "Web component", &[], &["vue", "svelte", "astro"]),
        (Markdown, "Markdown", &[], &["md", "mdx", "markdown"]),
        (Data, "JSON", &[], &["json", "jsonc", "json5", "jsonl"]),
        (Data, "YAML", &[], &["yaml", "yml"]),
        (Data, "TOML", &[], &["toml"]),
        (Data, "XML", &[], &["xml"]),
        (Data, "Table", &[], &["csv", "tsv"]),
        (Image, "Image", &[], &["png", "jpg", "jpeg", "gif", "webp", "avif", "heic", "bmp", "tif", "tiff", "ico", "icns", "svg"]),
        (Archive, "Archive", &[], &["zip", "tar", "gz", "tgz", "bz2", "xz", "zst", "7z", "rar", "jar", "dmg", "deb", "rpm"]),
        (Binary, "Binary", &[], &["exe", "dll", "so", "dylib", "a", "o", "lib", "bin", "wasm", "class", "pyc"]),
        (Binary, "Database", &[], &["db", "sqlite"]),
        (Binary, "Font", &[], &["ttf", "otf", "woff", "woff2"]),
        (Binary, "Audio", &[], &["mp3", "wav"]),
        (Binary, "Video", &[], &["mp4", "mov", "webm"]),
    ]
};

const CONFIGURATION: &str = "Configuration";

/// What the entry `name` is drawn as, and its type in words. A whole name
/// wins over an extension, so that Cargo.toml is a package; a dotfile is
/// configuration whatever it ends in (`.prettierrc.json`); and a name with
/// an extension nobody knows is taken without it, for `Dockerfile.dev`.
fn file_type(name: &str, dir: bool) -> (FileIconKind, &'static str) {
    if dir {
        return (FileIconKind::Folder, "Folder");
    }
    let name = name.to_lowercase();
    let named = |name: &str| FILE_TYPES.iter().find(|t| t.2.contains(&name)).map(|t| (t.0, t.1));
    if let Some(found) = named(&name) {
        return found;
    }
    if name.starts_with('.') {
        return (FileIconKind::Config, CONFIGURATION);
    }
    name.rsplit_once('.')
        .and_then(|(stem, extension)| {
            let known = FILE_TYPES.iter().find(|t| t.3.contains(&extension));
            known.map(|t| (t.0, t.1)).or_else(|| named(stem))
        })
        .unwrap_or((FileIconKind::File, "File"))
}

/// Runs git in `root`, on the whole repository or on what is at `path`
/// alone: literally, so that a name with `*` in it is no pattern.
fn git_z(root: &Path, args: &[&str], path: Option<&str>) -> Result<String, String> {
    let mut command = crate::proc::command("git");
    command.args(args).current_dir(root);
    if let Some(path) = path {
        command.arg("--").arg(format!(":(literal){path}"));
    }
    let output = command.output().map_err(|e| format!("could not run git: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Each changed path's status. `-z` keeps paths with spaces, quotes and
/// non-ASCII unquoted; `-uall` names every untracked file rather than its
/// directory, as ls-files does.
fn statuses(root: &Path, path: Option<&str>) -> Result<BTreeMap<String, Status>, String> {
    let text = git_z(root, &["status", "--porcelain=v1", "-z", "--untracked-files=all"], path)?;
    Ok(parse_status(&text))
}

/// A changed path's `FileTreeNode::status` and `status_words`.
#[derive(Debug, Clone, PartialEq)]
struct Status {
    status: &'static str,
    words: String,
}

/// `XY path\0`, and for a rename or copy `XY new\0old\0`: the old path is
/// gone from disk, so it is skipped. The R or C is in X for a rename in
/// the index, in Y for one in the worktree (`git add -N` of a moved file).
fn parse_status(text: &str) -> BTreeMap<String, Status> {
    let mut statuses = BTreeMap::new();
    let mut entries = text.split('\0');
    while let Some(entry) = entries.next() {
        let (Some(xy), Some(path)) = (entry.get(..2), entry.get(3..)) else {
            continue;
        };
        let (x, y) = (xy.as_bytes()[0], xy.as_bytes()[1]);
        if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
            entries.next();
        }
        let status = match (x, y) {
            (b'?', b'?') => "untracked",
            (b'R', _) | (_, b'R') => "renamed",
            (b'C', _) | (_, b'C') => "copied",
            (b'D', _) | (_, b'D') => "deleted",
            (b'A', _) => "added",
            _ => "modified",
        };
        statuses.insert(path.to_string(), Status { status, words: status_words(x, y) });
    }
    statuses
}

/// What git's two letters say: `x` of the index, which is staged, `y` of
/// the worktree, which is not.
fn status_words(x: u8, y: u8) -> String {
    let word = |letter: u8| match letter {
        b' ' => None,
        b'A' => Some("added"),
        b'D' => Some("deleted"),
        b'R' => Some("renamed"),
        b'C' => Some("copied"),
        _ => Some("modified"),
    };
    match (x, y) {
        (b'?', b'?') => return "untracked".into(),
        (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => return "conflicted".into(),
        _ => {}
    }
    match (word(x), word(y)) {
        (Some(x), Some(y)) if x == y => format!("{x}, staged and not staged"),
        (Some(x), Some(y)) => format!("{x}, staged; {y}, not staged"),
        (Some(x), None) => format!("{x}, staged"),
        (None, y) => format!("{}, not staged", y.unwrap_or("modified")),
    }
}

/// The entries of `dir` a tree outside a repository lists, by name: each
/// one's name, path and whether it is a directory. None hidden by a leading
/// dot, and a link is no directory, whatever it points at.
fn read_dir(dir: &Path) -> std::io::Result<Vec<(String, PathBuf, bool)>> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path(), e.file_type().is_ok_and(|t| t.is_dir()))))
        .filter(|(name, ..)| !name.starts_with('.'))
        .collect();
    entries.sort();
    Ok(entries)
}

/// Breadth first, so that a tree cut at the cap still has every top-level
/// entry. Symlinks are listed but never followed: a link to an ancestor
/// would loop.
fn walk(root: &Path, tree: &mut Builder) -> Result<(), String> {
    let mut queue = VecDeque::from([(root.to_path_buf(), String::new())]);
    let mut first = true;
    while let Some((dir, rel)) = queue.pop_front() {
        let entries = match read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if first => return Err(format!("{}: {e}", dir.display())),
            // A subdirectory we may not read is shown, empty.
            Err(_) => continue,
        };
        first = false;
        for (name, on_disk, is_dir) in entries {
            let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            if !tree.insert(&path, is_dir, None) {
                return Ok(());
            }
            if is_dir {
                queue.push_back((on_disk, path));
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct Builder {
    root: Dir,
    count: usize,
    truncated: bool,
}

#[derive(Default)]
struct Dir {
    /// Its own, which only an untracked nested repository has.
    status: Option<Status>,
    dirs: BTreeMap<String, Dir>,
    files: BTreeMap<String, Option<Status>>,
}

impl Builder {
    /// Adds `path` and the directories above it; false, and nothing added,
    /// once that would pass the cap.
    fn insert(&mut self, path: &str, is_dir: bool, status: Option<Status>) -> bool {
        let parts: Vec<&str> = path.split('/').collect();
        let (dirs, leaf) = if is_dir { (&parts[..], None) } else { (&parts[..parts.len() - 1], parts.last()) };

        let mut new = 0;
        let mut at = Some(&self.root);
        for name in dirs {
            at = at.and_then(|d| d.dirs.get(*name));
            if at.is_none() {
                new += 1;
            }
        }
        if let Some(leaf) = leaf {
            if !at.is_some_and(|d| d.files.contains_key(*leaf)) {
                new += 1;
            }
        }
        if self.count + new > MAX_ENTRIES {
            self.truncated = true;
            return false;
        }
        self.count += new;

        let mut at = &mut self.root;
        for name in dirs {
            at = at.dirs.entry(name.to_string()).or_default();
        }
        match leaf {
            Some(leaf) => {
                at.files.insert(leaf.to_string(), status);
            }
            None => at.status = status.or(at.status.take()),
        }
        true
    }
}

impl Dir {
    /// Directories first, then files, each alphabetical with case ignored
    /// (as editors list them).
    fn into_nodes(self, prefix: &str) -> Vec<FileTreeNode> {
        let path = |name: &str| if prefix.is_empty() { name.to_string() } else { format!("{prefix}/{name}") };
        let mut dirs: Vec<FileTreeNode> = self
            .dirs
            .into_iter()
            .map(|(name, mut dir)| {
                let own = dir.status.take();
                let children = dir.into_nodes(&path(&name));
                let changed = children.iter().any(|c| c.status.is_some());
                FileTreeNode {
                    path: path(&name),
                    icon: file_type(&name, true).0,
                    name,
                    dir: true,
                    status: own.as_ref().map(|s| s.status).or(changed.then_some("modified")).map(String::from),
                    status_words: own.map(|s| s.words),
                    children,
                }
            })
            .collect();
        let mut files: Vec<FileTreeNode> = self
            .files
            .into_iter()
            .map(|(name, status)| FileTreeNode {
                path: path(&name),
                icon: file_type(&name, false).0,
                name,
                dir: false,
                status: status.as_ref().map(|s| s.status.to_string()),
                status_words: status.map(|s| s.words),
                children: Vec::new(),
            })
            .collect();
        let by_name = |a: &FileTreeNode, b: &FileTreeNode| {
            (a.name.to_lowercase(), &a.name).cmp(&(b.name.to_lowercase(), &b.name))
        };
        dirs.sort_by(by_name);
        files.sort_by(by_name);
        dirs.extend(files);
        dirs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let output = crate::proc::command("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git must be installed to run this test");
        assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    }

    fn new_repo(dir: &Path) {
        git(dir, &["init", "-q"]);
        git(dir, &["config", "user.email", "t@example.com"]);
        git(dir, &["config", "user.name", "t"]);
        git(dir, &["config", "commit.gpgsign", "false"]);
    }

    fn count(nodes: &[FileTreeNode]) -> usize {
        nodes.iter().map(|n| 1 + count(&n.children)).sum()
    }

    fn fresh_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mirador-tree-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, rel: &str) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "x").unwrap();
    }

    fn find<'a>(nodes: &'a [FileTreeNode], path: &str) -> Option<&'a FileTreeNode> {
        nodes.iter().find_map(|n| if n.path == path { Some(n) } else { find(&n.children, path) })
    }

    fn names(nodes: &[FileTreeNode]) -> Vec<&str> {
        nodes.iter().map(|n| n.name.as_str()).collect()
    }

    #[test]
    fn a_repository_shows_what_git_sees_with_its_status() {
        let dir = fresh_dir("repo");
        new_repo(&dir);
        for f in ["clean.txt", "edited.txt", "gone.txt", "src/deep/lib.rs", "src/ok.rs", "docs/a.md"] {
            write(&dir, f);
        }
        std::fs::write(dir.join(".gitignore"), "target/\n").unwrap();
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-qm", "init"]);

        std::fs::write(dir.join("edited.txt"), "changed").unwrap();
        std::fs::remove_file(dir.join("gone.txt")).unwrap();
        std::fs::write(dir.join("src/deep/lib.rs"), "changed").unwrap();
        write(&dir, "new file é.txt");
        write(&dir, "fresh/inside.txt");
        write(&dir, "target/debug/out");
        // Contents of its own, or git would call it docs/a.md renamed.
        std::fs::write(dir.join("staged.txt"), "staged").unwrap();
        git(&dir, &["add", "staged.txt"]);
        git(&dir, &["rm", "-q", "docs/a.md"]);
        // A repository of its own inside this one, which git never lists into.
        write(&dir, "nested/inner.txt");
        new_repo(&dir.join("nested"));
        git(&dir.join("nested"), &["add", "."]);
        git(&dir.join("nested"), &["commit", "-qm", "inner"]);

        // Asked from a subdirectory, the tree is the repository's.
        let root = tree_root(&dir.join("src/deep"));
        assert_eq!(root, dir);
        let tree = list(&root).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert!(tree.repo);
        assert!(!tree.truncated);
        assert_eq!(tree.root, dir.to_string_lossy());
        // Directories first, then files; .gitignore is tracked, target/ is not.
        assert_eq!(
            names(&tree.nodes),
            ["docs", "fresh", "nested", "src", ".gitignore", "clean.txt", "edited.txt", "gone.txt", "new file é.txt", "staged.txt"]
        );
        let status = |p: &str| find(&tree.nodes, p).unwrap_or_else(|| panic!("{p} missing")).status.as_deref();
        assert_eq!(status("clean.txt"), None);
        assert_eq!(status("edited.txt"), Some("modified"));
        assert_eq!(status("gone.txt"), Some("deleted"));
        assert_eq!(status("docs/a.md"), Some("deleted"));
        assert_eq!(status("new file é.txt"), Some("untracked"));
        assert_eq!(status("fresh/inside.txt"), Some("untracked"));
        assert_eq!(status("staged.txt"), Some("added"));
        let words = |p: &str| find(&tree.nodes, p).unwrap().status_words.as_deref();
        assert_eq!(words("clean.txt"), None);
        assert_eq!(words("edited.txt"), Some("modified, not staged"));
        assert_eq!(words("docs/a.md"), Some("deleted, staged"));
        assert_eq!(words("nested"), Some("untracked"));
        assert_eq!(words("src"), None, "marked for what is under it");
        let icon = |p: &str| find(&tree.nodes, p).unwrap().icon;
        assert_eq!(icon("src"), FileIconKind::Folder);
        assert_eq!(icon("src/ok.rs"), FileIconKind::Rust);
        assert_eq!(icon("docs/a.md"), FileIconKind::Markdown);
        assert_eq!(icon(".gitignore"), FileIconKind::Config);
        // A change deep down marks every directory above it, and only those.
        assert_eq!(status("src/deep/lib.rs"), Some("modified"));
        assert_eq!(status("src/deep"), Some("modified"));
        assert_eq!(status("src"), Some("modified"));
        assert_eq!(status("src/ok.rs"), None);
        assert_eq!(names(&find(&tree.nodes, "src").unwrap().children), ["deep", "ok.rs"]);
        assert!(find(&tree.nodes, "target").is_none());
        let nested = find(&tree.nodes, "nested").unwrap();
        assert!(nested.dir && nested.children.is_empty());
        assert_eq!(nested.status.as_deref(), Some("untracked"));
    }

    #[test]
    fn a_name_tells_the_icon() {
        use FileIconKind::*;
        for (name, kind) in [
            ("main.rs", Rust),
            ("MAIN.RS", Rust),
            ("app.d.ts", JavaScript),
            ("setup.py", Python),
            ("pty.hpp", C),
            ("server.go", Code),
            ("install.sh", Shell),
            ("index.html", Web),
            ("README.md", Markdown),
            ("Photo.JPG", Image),
            ("backup.tar.gz", Archive),
            ("app.exe", Binary),
            ("notes.txt", Text),
            // The whole name before the extension.
            ("settings.toml", Data),
            ("Cargo.toml", Package),
            ("Cargo.lock", Lock),
            ("data.json", Data),
            ("package.json", Package),
            ("package-lock.json", Lock),
            ("pnpm-lock.yaml", Lock),
            ("compose.yaml", Docker),
            ("CMakeLists.txt", Make),
            // A dotfile, whatever it ends in, unless named.
            (".gitignore", Config),
            (".env.local", Config),
            (".prettierrc.json", Config),
            (".dockerignore", Docker),
            // Without its extension only when that says nothing.
            ("Dockerfile", Docker),
            ("Dockerfile.dev", Docker),
            ("dockerfile.rs", Rust),
            ("Makefile", Make),
            ("LICENSE", Text),
            ("mystery", File),
            ("rs", File),
            ("odd.", File),
            ("what.ever", File),
        ] {
            assert_eq!(file_type(name, false).0, kind, "{name}");
        }
        for name in ["src", "foo.rs", ".git", "Dockerfile"] {
            assert_eq!(file_type(name, true).0, Folder, "{name}/");
        }
    }

    #[test]
    fn a_repository_past_the_cap_keeps_its_top_level() {
        let dir = fresh_dir("repo-cap");
        new_repo(&dir);
        // "a/…" sorts before "z.txt": cut alphabetically, z.txt would go.
        for i in 0..MAX_ENTRIES {
            write(&dir, &format!("a/{i}"));
        }
        write(&dir, "z.txt");
        let tree = list(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert!(tree.truncated);
        assert_eq!(count(&tree.nodes), MAX_ENTRIES);
        assert_eq!(names(&tree.nodes), ["a", "z.txt"]);
    }

    #[test]
    fn a_rename_shows_the_new_path_only() {
        let statuses = parse_status(
            "R  new name.txt\0old name.txt\0 R moved.txt\0was.txt\0 M other.txt\0?? ünï.txt\0",
        );
        assert_eq!(statuses.len(), 4);
        // In the worktree, after `mv was.txt moved.txt && git add -N moved.txt`.
        assert_eq!(statuses["moved.txt"].status, "renamed");
        assert_eq!(statuses["new name.txt"].status, "renamed");
        assert_eq!(statuses["other.txt"].status, "modified");
        assert_eq!(statuses["ünï.txt"].status, "untracked");
    }

    #[test]
    fn a_status_says_what_is_staged() {
        for (xy, words) in [
            (" M", "modified, not staged"),
            ("M ", "modified, staged"),
            ("MM", "modified, staged and not staged"),
            ("A ", "added, staged"),
            ("AM", "added, staged; modified, not staged"),
            (" D", "deleted, not staged"),
            ("D ", "deleted, staged"),
            ("R ", "renamed, staged"),
            ("RM", "renamed, staged; modified, not staged"),
            (" T", "modified, not staged"),
            ("??", "untracked"),
            ("UU", "conflicted"),
            ("AA", "conflicted"),
            ("DD", "conflicted"),
            ("DU", "conflicted"),
            ("UD", "conflicted"),
        ] {
            let old = if xy.starts_with('R') { "old\0" } else { "" };
            assert_eq!(parse_status(&format!("{xy} f\0{old}"))["f"].words, words, "{xy}");
        }
    }

    #[test]
    fn a_files_info_has_the_lines_its_diff_shows() {
        let dir = fresh_dir("info-file");
        new_repo(&dir);
        std::fs::write(dir.join("a.rs"), "1\n2\n3\n").unwrap();
        std::fs::write(dir.join("gone.md"), "1\n2\n").unwrap();
        write(&dir, "old/deep.txt");
        std::fs::write(dir.join("bin.dat"), b"\0one").unwrap();
        write(&dir, "clean.txt");
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-qm", "init"]);
        // Part of it staged, part not: the diff counts both.
        std::fs::write(dir.join("a.rs"), "1\n2\n3\n4\n").unwrap();
        git(&dir, &["add", "a.rs"]);
        std::fs::write(dir.join("a.rs"), "2\n3\n4\n5\n").unwrap();
        std::fs::remove_file(dir.join("gone.md")).unwrap();
        std::fs::remove_dir_all(dir.join("old")).unwrap();
        std::fs::write(dir.join("bin.dat"), b"\0two").unwrap();
        std::fs::write(dir.join("new [1].txt"), "1\n2\n").unwrap();
        std::fs::write(dir.join("huge.txt"), "x\n".repeat(400_000)).unwrap();

        let info = |p: &str| info(&dir, p).unwrap_or_else(|e| panic!("{p}: {e}"));
        let lines = |i: &FileTreeInfo| i.additions.zip(i.deletions);
        let a = info("a.rs");
        assert_eq!((a.type_name.as_str(), a.size, a.executable), ("Rust source", Some(8), false));
        assert!(a.modified.unwrap() > 1_600_000_000);
        assert_eq!(lines(&a), Some((2, 1)));
        let shown = &crate::diff::load(&dir, crate::diff::WORKTREE, Some("a.rs")).unwrap().files[0];
        assert_eq!(lines(&a), Some((shown.additions, shown.deletions)));
        assert_eq!(lines(&info("clean.txt")), None);
        assert_eq!(lines(&info("new [1].txt")), Some((2, 0)));
        // Not counted is not zero.
        assert_eq!(lines(&info("bin.dat")), None);
        assert_eq!(lines(&info("huge.txt")), None);
        // Deleted: nothing on disk to say, but its type and its lines.
        let gone = info("gone.md");
        assert_eq!((gone.type_name.as_str(), gone.size, gone.modified), ("Markdown", None, None));
        assert_eq!(lines(&gone), Some((0, 2)));
        // Its directory gone with it.
        assert_eq!(lines(&info("old/deep.txt")), Some((0, 1)));
        let old = info("old");
        assert_eq!((old.type_name.as_str(), old.files, old.changed), ("Folder", Some(1), Some(1)));
        assert!(super::info(&dir, "never.txt").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_directorys_info_counts_what_the_tree_lists() {
        let dir = fresh_dir("info-dir");
        new_repo(&dir);
        std::fs::write(dir.join(".gitignore"), "node_modules/\n").unwrap();
        for f in ["src/a.rs", "src/b.rs", "src/moved.rs", "src/deep/c.rs", "src/deep/er/d.rs", "sr[c]/x", "other/y"] {
            std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            std::fs::write(dir.join(f), format!("{f}\n")).unwrap();
        }
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-qm", "init"]);
        write(&dir, "src/node_modules/many/files.js");
        write(&dir, "src/new.rs");
        write(&dir, "src/deep/er/d.rs");
        std::fs::remove_file(dir.join("src/b.rs")).unwrap();
        // Out of src: the tree has it in other/ alone.
        git(&dir, &["mv", "src/moved.rs", "other/moved.rs"]);
        write(&dir, "nested/inner.txt");
        new_repo(&dir.join("nested"));

        let counts = |p: &str| {
            let i = info(&dir, p).unwrap_or_else(|e| panic!("{p}: {e}"));
            assert_eq!((i.type_name.as_str(), i.size), ("Folder", None));
            (i.files, i.folders, i.changed)
        };
        // a.rs, the deleted b.rs and new.rs; deep/.
        assert_eq!(counts("src"), (Some(3), Some(1), Some(3)));
        let tree = list(&dir).unwrap();
        assert_eq!(find(&tree.nodes, "src").unwrap().children.len(), 4, "as the tree lists it");
        assert_eq!(counts("src/deep"), (Some(1), Some(1), Some(1)));
        assert_eq!(counts("other"), (Some(2), Some(0), Some(1)));
        // Itself, and not the src/ it would match as a pattern.
        assert_eq!(counts("sr[c]"), (Some(1), Some(0), Some(0)));
        assert_eq!(counts("nested"), (None, None, None));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_directorys_info_outside_a_repository_leaves_hidden_entries_out() {
        let dir = fresh_dir("info-plain");
        for f in ["d/a.txt", "d/b.txt", "d/.hidden", "d/e/f.txt"] {
            write(&dir, f);
        }
        let d = info(&dir, "d").unwrap();
        let file = info(&dir, "d/a.txt").unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((d.files, d.folders, d.changed), (Some(2), Some(1), None));
        assert_eq!((file.size, file.additions), (Some(1), None));
    }

    #[test]
    fn an_info_stays_in_the_tree() {
        let dir = fresh_dir("info-out");
        let root = dir.join("root");
        write(&root, "in.txt");
        write(&dir, "outside.txt");
        let absolute = dir.join("outside.txt").to_string_lossy().into_owned();
        for bad in ["", "..", "../outside.txt", "x/../../outside.txt", absolute.as_str()] {
            assert!(info(&root, bad).is_err(), "{bad:?} answered");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{symlink, PermissionsExt};
            std::fs::write(dir.join("outside.txt"), "a long secret\nof three\nlines\n").unwrap();
            symlink(&absolute, root.join("link.txt")).unwrap();
            symlink(&dir, root.join("out")).unwrap();
            let link = FileTreeInfo {
                type_name: "Symbolic link".into(),
                target: Some(absolute.clone()),
                ..Default::default()
            };
            let says = |rel: &str| FileTreeInfo { modified: None, ..info(&root, rel).unwrap() };
            // The link, and nothing of what it points at.
            assert_eq!(says("link.txt"), link);
            assert_eq!(says("out").target, Some(dir.to_string_lossy().into_owned()));
            assert!(info(&root, "out/outside.txt").unwrap_err().contains("outside"));
            // Untracked in a repository, where a file's diff reads it.
            new_repo(&root);
            git(&root, &["add", "in.txt"]);
            git(&root, &["commit", "-qm", "init"]);
            assert_eq!(says("link.txt"), link);
            // Nor is it tracked for what was, when it was a directory.
            write(&root, "docs/x");
            git(&root, &["add", "docs"]);
            git(&root, &["commit", "-qm", "docs"]);
            std::fs::remove_dir_all(root.join("docs")).unwrap();
            symlink(&absolute, root.join("docs")).unwrap();
            assert_eq!(says("docs"), link);

            std::fs::set_permissions(root.join("in.txt"), std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(info(&root, "in.txt").unwrap().executable);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn outside_a_repository_walks_the_directory_without_hidden_entries() {
        let dir = fresh_dir("plain");
        for f in ["b.txt", "A.txt", "Zdir/x.txt", "adir/y.txt", ".hidden", ".dotdir/z.txt"] {
            write(&dir, f);
        }
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        // temp_dir is no repository here, or this test would see one.
        assert_eq!(tree_root(&dir), dir);
        let tree = list(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert!(!tree.repo);
        assert_eq!(names(&tree.nodes), ["adir", "empty", "Zdir", "A.txt", "b.txt"]);
        assert_eq!(find(&tree.nodes, "Zdir/x.txt").unwrap().status, None);
        assert!(tree.nodes.iter().all(|n| n.status.is_none()));
    }

    #[test]
    fn a_tree_past_the_cap_is_cut_and_says_so() {
        let dir = fresh_dir("cap");
        write(&dir, "top.txt");
        for i in 0..MAX_ENTRIES {
            write(&dir, &format!("many/{i}"));
        }
        let tree = list(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert!(tree.truncated);
        assert_eq!(count(&tree.nodes), MAX_ENTRIES);
        // Breadth first: the top level is whole.
        assert_eq!(names(&tree.nodes), ["many", "top.txt"]);
    }

    #[test]
    fn a_row_resolves_under_the_root_and_nowhere_else() {
        let dir = fresh_dir("resolve");
        let root = dir.join("root");
        write(&root, "src/main rs.txt");
        write(&dir, "outside.txt");

        assert_eq!(resolve(&root, "src/main rs.txt").unwrap(), root.join("src/main rs.txt"));
        assert_eq!(resolve(&root, "src").unwrap(), root.join("src"));
        for bad in ["", "../outside.txt", "src/../../outside.txt", "./src", "src/missing.txt"] {
            assert!(resolve(&root, bad).is_err(), "{bad:?} resolved");
        }
        // A deleted file passes the check alone, for the diff of it.
        assert!(check_relative("src/missing.txt").is_ok());
        assert!(check_relative("src/../x").is_err());
        let absolute = dir.join("outside.txt");
        assert!(resolve(&root, &absolute.to_string_lossy()).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&absolute, root.join("link.txt")).unwrap();
            assert!(resolve(&root, "link.txt").unwrap_err().contains("outside"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_path_for_a_diff_is_made_relative_to_the_root() {
        let dir = fresh_dir("relative");
        let root = dir.join("repo");
        write(&root, "src/main.rs");
        write(&dir, "outside.txt");

        let abs = |rel: &str| root.join(rel).to_string_lossy().into_owned();
        assert_eq!(relative_to(&root, &abs("src/main.rs")).unwrap(), "src/main.rs");
        // Deleted from disk, it is still a file to diff.
        assert_eq!(relative_to(&root, &abs("src/gone.rs")).unwrap(), "src/gone.rs");
        assert_eq!(relative_to(&root, "src/main.rs").unwrap(), "src/main.rs");
        // A relative path is rebuilt from its components too: stored as
        // the field says, one `/` apart, whoever wrote it.
        assert_eq!(relative_to(&root, "src//main.rs").unwrap(), "src/main.rs");
        #[cfg(windows)]
        assert_eq!(relative_to(&root, "src\\main.rs").unwrap(), "src/main.rs");
        assert!(relative_to(&root, &dir.join("outside.txt").to_string_lossy()).is_err());
        assert!(relative_to(&root, "../outside.txt").is_err());
        assert!(relative_to(&root, &abs("")).is_err(), "the root itself is no file");
        // Spelled through a link to the root, it is the same file.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&root, dir.join("alias")).unwrap();
            let aliased = dir.join("alias/src/gone.rs");
            assert_eq!(relative_to(&root, &aliased.to_string_lossy()).unwrap(), "src/gone.rs");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unreadable_root_is_an_error() {
        let missing = std::env::temp_dir().join("mirador-tree-no-such-dir");
        assert!(list(&missing).is_err());
    }
}
