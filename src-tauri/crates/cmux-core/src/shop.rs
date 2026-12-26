//! Team shops: a shop is a git repository of teams, on any host, that
//! Mirador reads with plain `git` (the format is the official shop's
//! README, <https://github.com/SuperHomer/mirador-teams>).
//!
//! A shop's URL comes from the person or from a shared link, and goes to
//! `git` as an argument. Some forms make git run a command rather than
//! fetch (`ext::sh -c …`), read a local path, or hand ssh an option
//! (`-oProxyCommand=…` as a host), so only the remote forms below pass.

const ACCEPTED: &str = "a shop is a git remote: https://host/path, ssh://[user@]host[:port]/path or user@host:path";

/// Whether `url` is a remote a shop may be fetched from: `https://`,
/// `ssh://` or scp-like `user@host:path`. Anything else is refused with
/// why, and the forms that are accepted.
pub fn check_url(url: &str) -> Result<(), String> {
    let refuse = |why: &str| Err(format!("{why}: {ACCEPTED}"));
    if url.is_empty() {
        return refuse("no URL");
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return refuse("a URL has no spaces or control characters");
    }
    if url.starts_with('-') {
        return refuse("a URL cannot start with `-`");
    }
    // `<transport>::<address>` runs a remote helper: `ext::` a command.
    if let Some((transport, _)) = url.split_once("::") {
        if !transport.is_empty() && transport.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
            return refuse(&format!("`{transport}::` is a git transport, not a remote"));
        }
    }
    if let Some((scheme, rest)) = url.split_once("://") {
        return match scheme {
            "https" | "ssh" => remote(rest).or_else(|why| refuse(&why)),
            _ => refuse(&format!("`{scheme}://` is not https or ssh")),
        };
    }
    // scp-like, which git takes only when no `/` comes before the `:`.
    // The `user@` is required: `C:\x` would otherwise be host `C`.
    match url.split_once(':') {
        Some((left, path)) if !left.contains('/') && left.contains('@') => {
            let (user, host) = left.split_once('@').unwrap_or_default();
            if user.is_empty() || host.is_empty() || path.is_empty() {
                return refuse("user@host:path needs a user, a host and a path");
            }
            names(user, host).or_else(|why| refuse(&why))
        }
        _ => refuse("a local path is not a shop"),
    }
}

/// The part after `https://` or `ssh://`: `[user@]host[:port]/path`.
fn remote(rest: &str) -> Result<(), String> {
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    // git decodes an ssh:// URL before splitting it, so `%2D` is a `-`.
    if authority.contains('%') {
        return Err("a user or host cannot be percent-encoded".into());
    }
    let (user, host_port) = authority.rsplit_once('@').unwrap_or(("", authority));
    let (host, port) = host_port.split_once(':').unwrap_or((host_port, ""));
    if host.is_empty() {
        return Err("the URL has no host".into());
    }
    if host_port.contains(':') && (port.is_empty() || !port.chars().all(|c| c.is_ascii_digit())) {
        return Err(format!("`{port}` is not a port"));
    }
    if path.is_empty() {
        return Err("the URL has no path".into());
    }
    if user.contains(':') {
        return Err("a URL takes no password: use a git credential helper".into());
    }
    names(user, host)
}

/// ssh takes a host or user beginning with `-` as an option.
fn names(user: &str, host: &str) -> Result<(), String> {
    if user.starts_with('-') || host.starts_with('-') {
        return Err("a user or host cannot start with `-`".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The forms a shop is shared in, on GitHub, GitLab and Azure DevOps.
    #[test]
    fn a_remote_on_any_host_is_accepted() {
        for url in [
            "https://github.com/SuperHomer/mirador-teams",
            "https://github.com/SuperHomer/mirador-teams.git",
            "https://dev.azure.com/acme/Tools/_git/teams",
            "https://acme@dev.azure.com/acme/Tools/_git/teams",
            "https://git.example.com:8443/teams.git",
            "ssh://git@gitlab.com/group/shop.git",
            "ssh://gitlab.com/group/shop.git",
            "ssh://git@git.example.com:2222/teams.git",
            "git@github.com:SuperHomer/mirador-teams.git",
            "git@ssh.dev.azure.com:v3/acme/Tools/teams",
        ] {
            assert_eq!(check_url(url), Ok(()), "{url}");
        }
    }

    /// Each refusal names the forms that are accepted.
    #[test]
    fn anything_else_is_refused() {
        for url in [
            "",
            "https://github.com/a b",
            "https://github.com/a\tb",
            "https://github.com/a\nb",
            "-uhttps://github.com/x",
            "ext::sh -c touch% /tmp/pwned",
            "ext::sh",
            "fd::3",
            "https::github.com/x",
            "file:///srv/teams.git",
            "http://github.com/x",
            "git://github.com/x",
            "ftp://github.com/x",
            "https://",
            "https:///x",
            "https://github.com",
            "https://github.com/",
            "https://github.com:x/y",
            "https://github.com:/y",
            "https://-oProxyCommand=x/y",
            "https://-u@github.com/y",
            "ssh://-oProxyCommand=x/y",
            "ssh://-l@host/y",
            "ssh://git:secret@host/y",
            "https://user:secret@host/y",
            "ssh://%2DoProxyCommand=x/y",
            "ssh://%2Dl@host/y",
            "-oProxyCommand=x@host:y",
            "git@-oProxyCommand=x:y",
            "-git@host:y",
            "@host:y",
            "git@:y",
            "git@host:",
            "host:path",
            "/srv/teams.git",
            "./teams",
            "../teams",
            "teams",
            "~/teams",
            "C:\\teams",
            "C:/teams",
            "./git@host:x",
        ] {
            let err = check_url(url).expect_err(url);
            assert!(err.contains(ACCEPTED), "{url}: {err}");
        }
    }
}
