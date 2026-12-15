//! What account each harness is signed in with, read from the files it
//! keeps: how it is billed (a plan or an API key), the plan, and the
//! plan's limits where the harness writes them down.
//!
//! Claude Code keeps its account in `.claude.json` (`$CLAUDE_CONFIG_DIR`,
//! else the home directory): an `oauthAccount` is a plan's sign-in, with
//! its `organizationType` and `emailAddress`. An `apiKeyHelper` in
//! `settings.json` makes it an API key. A key in `ANTHROPIC_API_KEY` is
//! used only if the person said yes to it: Claude Code asks once, and
//! records the answer in `.claude.json`'s `customApiKeyResponses`, each
//! list holding a suffix of a key approved or rejected. Only how many
//! entries each list has is read, never an entry. Claude Code writes its
//! limits nowhere on disk of its own: they come from what it pipes to its
//! status line, which `mira claude-statusline` keeps as a snapshot, one
//! per config directory (`claude-limits*.json` in Mirador's data
//! directory). Each config directory is its own account, with its own
//! `.claude.json`, settings and transcripts: [`claude_homes`] says which
//! are shown. `ANTHROPIC_BASE_URL`
//! set is a gateway it sends to instead of Anthropic's API, shown by host.
//!
//! Codex keeps its login in `$CODEX_HOME/auth.json` (`~/.codex`):
//! `auth_mode` is `chatgpt` for a plan, `apikey` for a key, and a key
//! stored in `OPENAI_API_KEY` is one too; `tokens` without a mode is an
//! older Codex's ChatGPT sign-in. `OPENAI_API_KEY` in the environment is
//! used only when that file holds no login at all — the opposite of
//! Claude Code, whose key wins. A `model_provider` in `config.toml` that
//! names one of its `model_providers` (any but the built-in `openai`) is
//! where Codex sends instead, whatever `auth.json` holds: the account is
//! that provider's (its `name` and `base_url`'s host), on a key when the
//! variable its `env_key` names is set — whether it is set, never what it
//! holds — or, for one with `requires_openai_auth`, on the same login as
//! OpenAI's, since it is a proxy Codex signs in to as to OpenAI. On
//! OpenAI, `OPENAI_BASE_URL` set is shown by host. Codex's limits are in
//! its rollouts: each `event_msg` `token_count` carries the `rate_limits`
//! the server last sent for one bucket, told apart by `limit_id` (`codex`,
//! `premium`, …): a `primary` and a `secondary` window, either possibly
//! null, and the `plan_type`. A bucket's newest line with a window is its
//! latest word; the account's limits are every bucket's. Only rollouts on
//! the provider Codex is set to now count for limits and the plan: a
//! rollout's `session_meta` line names its `model_provider` (none from an
//! older Codex, which ran on OpenAI).
//!
//! What each used over the plans' windows (five hours, seven days) is
//! added up from the same files: Claude Code's transcripts
//! (`projects/<project>/<session>.jsonl` and its subagents', which bill
//! too) by each reply's `usage` and `timestamp` — on a plan, only the
//! replies of the account signed in now, by which account each session's
//! record ([`session_account`]) says it was on then; a session with no
//! record counts — and Codex's rollouts by
//! each `token_count`'s `info.last_token_usage`. A file last written
//! before the longer window is not opened. A [`UsageCache`] keeps what
//! each file's lines counted and reads only what was appended since, so
//! reading every minute costs a directory listing and the new lines; the
//! windows are summed from those at each read.
//!
//! agy (Antigravity CLI) keeps its quota on Google's servers, not on
//! disk: `agy usage --json` asks for it, and prints the weekly buckets
//! each group of models shares, by the fraction left. It is run only where
//! agy is installed and has been used (`~/.gemini/antigravity-cli`), at
//! most every few minutes, on a thread of its own, and killed after a few
//! seconds: one not signed in waits a minute for a code on stdin. Until it
//! has answered, and when it cannot, there is no Antigravity account.
//!
//! Only the shape of a login is read, never a credential: the key and the
//! tokens are skipped while parsing, and the environment is only asked
//! whether a key is set. Nothing here is a documented format: every field
//! is optional, and a line that does not parse is skipped.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use cmux_protocol::{AccountUsage, Harness, LimitWindow, Login, TokenTotals};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::pricing::Usage;
use crate::transcript::{parse_timestamp, subagent_dir, usage_of, Cache, Feed};

const FIVE_HOURS_MS: u64 = 5 * 3600 * 1000;
const SEVEN_DAYS_MS: u64 = 7 * 24 * 3600 * 1000;

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ClaudeJson {
    oauth_account: Option<OauthAccount>,
    custom_api_key_responses: Option<KeyResponses>,
}

/// Claude Code's answers about a key in the environment: counted, never
/// read — `IgnoredAny` drops each entry unread.
#[derive(Deserialize, Default)]
#[serde(default)]
struct KeyResponses {
    approved: Vec<IgnoredAny>,
    rejected: Vec<IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OauthAccount {
    /// `claude_max`, `claude_pro`, `claude_team`…: the plan by the name
    /// people buy it under. `billingType` (`stripe_subscription`) says how
    /// it is paid, not which plan, and `userRateLimitTier` is often null.
    organization_type: Option<String>,
    email_address: Option<String>,
    /// The organization signed in to; a personal plan's is named after
    /// its email, `<email>'s Organization`.
    organization_name: Option<String>,
    /// Who is signed in and to which organization, by id: the pair a
    /// plan's limits belong to.
    account_uuid: Option<String>,
    organization_uuid: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ClaudeSettings {
    api_key_helper: Option<IgnoredAny>,
}

#[derive(Deserialize, Default)]
struct CodexAuth {
    auth_mode: Option<String>,
    /// Only whether it is there: `IgnoredAny` drops the key unread.
    #[serde(rename = "OPENAI_API_KEY")]
    api_key: Option<IgnoredAny>,
    tokens: Option<IgnoredAny>,
}

/// What of Codex's `config.toml` says where it sends its requests.
#[derive(Deserialize, Default)]
struct CodexConfig {
    model_provider: Option<String>,
    #[serde(default)]
    model_providers: std::collections::HashMap<String, CodexProvider>,
}

/// One of `model_providers`: `env_key` names the variable holding its key,
/// and `requires_openai_auth` says it takes Codex's own OpenAI login instead.
#[derive(Deserialize)]
struct CodexProvider {
    name: Option<String>,
    base_url: Option<String>,
    env_key: Option<String>,
    #[serde(default)]
    requires_openai_auth: bool,
}

/// How Codex signs in to OpenAI: the login it stored in `auth.json`, and
/// only with none there a key in the environment.
fn codex_login(codex_home: &Path, is_set: &dyn Fn(&str) -> bool) -> Login {
    let auth = read_json::<CodexAuth>(&codex_home.join("auth.json"));
    match auth.auth_mode.as_deref() {
        _ if auth.api_key.is_some() => Login::ApiKey,
        Some("apikey") => Login::ApiKey,
        Some("chatgpt") => Login::Subscription,
        None if auth.tokens.is_some() => Login::Subscription,
        _ if is_set("OPENAI_API_KEY") => Login::ApiKey,
        _ => Login::None,
    }
}

/// A provider as the account shows it: its name and its base URL's host,
/// `Azure OpenAI · llm.example:4000`, or whichever of them there is.
fn provider(name: Option<&str>, base_url: Option<&str>) -> Option<String> {
    let name = name.filter(|n| !n.is_empty());
    match (name, base_url.and_then(url_host)) {
        (Some(name), Some(host)) => Some(format!("{name} · {host}")),
        (name, host) => name.or(host).map(String::from),
    }
}

/// The `host:port` of a URL, without any user or password in it.
fn url_host(url: &str) -> Option<&str> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    (!host.is_empty()).then_some(host)
}

/// A JSON file as `T`, or its default when it is missing or does not parse.
fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

/// One Claude Code account to read: its config directory (settings and
/// transcripts), its `.claude.json`, and the name `claudeAccounts` gives
/// it, if any.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaudeHome {
    pub json: PathBuf,
    pub dir: PathBuf,
    pub name: Option<String>,
}

impl ClaudeHome {
    /// The account with its `.claude.json` at `json`, its files in `dir`.
    pub fn new(json: &Path, dir: &Path) -> Self {
        Self { json: json.into(), dir: dir.into(), name: None }
    }
}

/// Every Claude Code account to show, each directory once: the default
/// one (`env_dir`, `$CLAUDE_CONFIG_DIR` as the app sees it, else `~/.claude`
/// beside `~/.claude.json`), then the `configured` ones, then those `seen`
/// on agents. Any directory named explicitly keeps its `.claude.json`
/// inside it, as Claude Code does. A configured name names its directory
/// wherever it comes in the list, the default's included.
pub fn claude_homes(
    home: &Path,
    env_dir: Option<&Path>,
    configured: &[crate::config::ClaudeAccount],
    seen: &[PathBuf],
) -> Vec<ClaudeHome> {
    let at = |dir: &Path| ClaudeHome::new(&dir.join(".claude.json"), dir);
    let default = env_dir.map_or_else(|| ClaudeHome::new(&home.join(".claude.json"), &home.join(".claude")), at);
    let named = configured.iter().map(|a| ClaudeHome {
        name: Some(a.name.clone()).filter(|n| !n.is_empty()),
        ..at(Path::new(&a.config_dir))
    });
    let mut homes: Vec<ClaudeHome> = Vec::new();
    for h in std::iter::once(default).chain(named).chain(seen.iter().map(|d| at(d))) {
        match homes.iter_mut().find(|k| same_dir(&k.dir, &h.dir)) {
            Some(k) => k.name = k.name.take().or(h.name),
            None => homes.push(h),
        }
    }
    homes
}

/// [`claude_homes`] on this machine: the home directory, the app's own
/// `CLAUDE_CONFIG_DIR` (empty is unset), the `claudeAccounts` in
/// mirador.json, and `seen`.
pub fn claude_homes_here(seen: &[PathBuf]) -> Vec<ClaudeHome> {
    let home = crate::config::home_dir().map(PathBuf::from).unwrap_or_default();
    let env_dir = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
    let configured = crate::config::claude_accounts_in(&crate::config::load().0);
    claude_homes(&home, env_dir.as_deref(), &configured, seen)
}

/// Whether two paths name one directory as written: `a/b/` is `a/b`. Not
/// through links, which would need the directory to exist.
pub(crate) fn same_dir(a: &Path, b: &Path) -> bool {
    a.components().eq(b.components())
}

/// What a Claude row is called: its configured `name`; else the
/// organization it is signed in to, unless that is a personal plan's
/// (`<email>'s Organization`); else its email's domain; else its
/// directory's name. Never the whole email, which the sidebar would show.
pub fn claude_label(name: Option<&str>, org: Option<&str>, email: Option<&str>, dir: &Path) -> Option<String> {
    let nonblank = |s: &&str| !s.trim().is_empty();
    name.filter(nonblank)
        .or(org.filter(nonblank).filter(|o| !o.ends_with("'s Organization")))
        .or(email.and_then(|e| e.rsplit_once('@')).map(|(_, domain)| domain).filter(nonblank))
        .map(|s| s.trim().to_string())
        .or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()))
}

/// Which account each Claude Code agent runs on, kept between reads: the
/// agent list is built on every change of the workspace, so a process's
/// environment is read once per process, and a `.claude.json` (megabytes
/// of project history, some of them) again only once it changed.
#[derive(Default)]
pub struct AgentAccounts {
    /// Each agent process's `CLAUDE_CONFIG_DIR`, if set.
    env: std::collections::HashMap<u32, Option<String>>,
    /// Each `.claude.json`'s organization and email, as of its mtime.
    signed_in: std::collections::HashMap<PathBuf, SignedIn>,
}

/// Who a `.claude.json` is signed in as, and when the file was written.
struct SignedIn {
    modified: Option<std::time::SystemTime>,
    org: Option<String>,
    email: Option<String>,
}

impl AgentAccounts {
    /// The config directory an agent runs with ([`crate::agents::claude_config_dir`]),
    /// its process `pid` and the transcript its hooks reported; None for
    /// the default account.
    pub fn config_dir(&mut self, pid: Option<u32>, transcript: Option<&Path>) -> Option<PathBuf> {
        let env = pid.and_then(|pid| {
            self.env
                .entry(pid)
                .or_insert_with(|| crate::proc_env::process_env_var(pid, "CLAUDE_CONFIG_DIR"))
                .clone()
        });
        crate::agents::claude_config_dir(env.as_deref(), transcript)
    }

    /// Every distinct config directory of `agents`, each a process and a
    /// transcript: the accounts seen in use, for [`UsageCache::accounts`].
    /// Forgets the processes not among them.
    pub fn seen(&mut self, agents: &[(Option<u32>, Option<PathBuf>)]) -> Vec<PathBuf> {
        self.env.retain(|pid, _| agents.iter().any(|(p, _)| *p == Some(*pid)));
        let mut dirs: Vec<PathBuf> = Vec::new();
        for (pid, transcript) in agents {
            if let Some(dir) = self.config_dir(*pid, transcript.as_deref()) {
                if !dirs.iter().any(|d| same_dir(d, &dir)) {
                    dirs.push(dir);
                }
            }
        }
        dirs
    }

    /// The account an agent on `dir` (None: the default) is shown under:
    /// that directory, as one of `homes` names it, and its label, as its
    /// usage row has it ([`claude_label`]). None when `homes` has no such
    /// directory, which [`claude_homes`] given it as seen always does.
    pub fn account(&mut self, homes: &[ClaudeHome], dir: Option<&Path>) -> Option<(PathBuf, Option<String>)> {
        let home = match dir {
            None => homes.first()?,
            Some(dir) => homes.iter().find(|h| same_dir(&h.dir, dir))?,
        };
        let modified = std::fs::metadata(&home.json).and_then(|m| m.modified()).ok();
        let fresh = self.signed_in.get(&home.json).is_some_and(|s| s.modified == modified);
        if !fresh {
            let account = read_json::<ClaudeJson>(&home.json).oauth_account;
            let (org, email) = account.map_or((None, None), |a| (a.organization_name, a.email_address));
            self.signed_in.insert(home.json.clone(), SignedIn { modified, org, email });
        }
        let s = &self.signed_in[&home.json];
        let label = claude_label(home.name.as_deref(), s.org.as_deref(), s.email.as_deref(), &home.dir);
        Some((home.dir.clone(), label))
    }
}

/// Claude Code's account, from its `.claude.json`, and its settings and
/// transcripts under `home`'s directory, `api_key_in_env` being whether
/// `ANTHROPIC_API_KEY` is set, `base_url` `ANTHROPIC_BASE_URL`'s value and
/// `now_ms` the time the windows end. The plan's windows come from the
/// status line's snapshot at `limits`.
pub fn claude_usage(
    home: &ClaudeHome,
    api_key_in_env: bool,
    base_url: Option<&str>,
    now_ms: u64,
    limits: &Path,
    sessions: &Path,
) -> AccountUsage {
    UsageCache::default().claude(home, api_key_in_env, base_url, now_ms, limits, sessions)
}

/// Codex's account, from `config.toml` and `auth.json` under `codex_home`
/// and the limits in its newest rollout, `is_set` saying whether an
/// environment variable is set (never what it holds), `base_url` being
/// `OPENAI_BASE_URL`'s value and `now_ms` the time the windows end.
pub fn codex_usage(codex_home: &Path, is_set: &dyn Fn(&str) -> bool, base_url: Option<&str>, now_ms: u64) -> AccountUsage {
    UsageCache::default().codex(codex_home, is_set, base_url, now_ms)
}

/// What every recent transcript and rollout counted, kept between reads:
/// a file is read again only from where the last read stopped, or from
/// its start once it shrank.
#[derive(Default)]
pub struct UsageCache {
    claude: Cache<Replies>,
    codex: Cache<Calls>,
    antigravity: std::sync::Arc<std::sync::Mutex<AgyQuota>>,
}

/// agy's quota as last asked for, shared with the thread that asks.
#[derive(Default)]
struct AgyQuota {
    usage: Option<AccountUsage>,
    asked: Option<std::time::Instant>,
    asking: bool,
}

/// How often agy is asked for its quota, however often usage is read.
const AGY_EVERY: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// How long `agy usage` has to answer before it is killed.
const AGY_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

impl UsageCache {
    /// Every harness's account, from where each keeps it on this machine:
    /// a Claude Code one for each of [`claude_homes`], `seen` being the
    /// config directories agents were seen running in.
    pub fn accounts(&mut self, seen: &[PathBuf]) -> Vec<AccountUsage> {
        let home = crate::config::home_dir().map(PathBuf::from).unwrap_or_default();
        let homes = claude_homes_here(seen);
        // The key Claude Code sees is its pane's: the interactive shell's
        // environment, which a Dock-launched app does not inherit, or the
        // app's own, which its panes do. On Windows the shell's is never
        // known (no `-ilc` lookup), so the app's own decides.
        let api_key_in_env = crate::pty::shell::interactive_anthropic_key() == Some(true)
            || std::env::var_os("ANTHROPIC_API_KEY").is_some_and(|v| !v.is_empty());
        let codex_home = std::env::var_os("CODEX_HOME").map_or_else(|| home.join(".codex"), PathBuf::from);
        let is_set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
        let value = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        let now_ms = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let files = |dir: &Path| (claude_limits_path_for(Some(dir)), claude_sessions_dir_for(Some(dir)));
        let mut accounts =
            self.claudes(&homes, api_key_in_env, value("ANTHROPIC_BASE_URL").as_deref(), now_ms, &files);
        accounts.push(self.codex(&codex_home, &is_set, value("OPENAI_BASE_URL").as_deref(), now_ms));
        accounts.extend(self.antigravity(&home));
        accounts
    }

    /// agy's account as last read, never waited for: once the last answer
    /// is [`AGY_EVERY`] old, a thread asks again, and the read after it
    /// shows what it got.
    fn antigravity(&self, home: &Path) -> Option<AccountUsage> {
        let mut quota = self.antigravity.lock().unwrap();
        if !quota.asking && quota.asked.is_none_or(|t| t.elapsed() >= AGY_EVERY) {
            quota.asking = true;
            let shared = self.antigravity.clone();
            let home = home.to_path_buf();
            std::thread::spawn(move || {
                let usage = agy_program(&home)
                    .filter(|_| home.join(".gemini").join("antigravity-cli").is_dir())
                    .and_then(|program| read_antigravity(&program, AGY_DEADLINE));
                let mut quota = shared.lock().unwrap();
                *quota = AgyQuota { usage, asked: Some(std::time::Instant::now()), asking: false };
            });
        }
        quota.usage.clone()
    }

    /// Each of `homes`' accounts, as [`UsageCache::claude`] reads one,
    /// `files` giving a config directory's snapshot and sessions' records.
    pub fn claudes(
        &mut self,
        homes: &[ClaudeHome],
        api_key_in_env: bool,
        base_url: Option<&str>,
        now_ms: u64,
        files: &dyn Fn(&Path) -> (PathBuf, PathBuf),
    ) -> Vec<AccountUsage> {
        let mut accounts = Vec::new();
        let mut transcripts = Vec::new();
        for h in homes {
            let (limits, sessions) = files(&h.dir);
            let (usage, read) = self.claude_read(h, api_key_in_env, base_url, now_ms, &limits, &sessions);
            accounts.push(usage);
            transcripts.extend(read);
        }
        // Once, over every account's: one cache holds them all.
        self.claude.retain(|p| transcripts.iter().any(|t| t == p));
        accounts
    }

    /// [`claude_usage`], reading only what changed since the last call.
    pub fn claude(
        &mut self,
        home: &ClaudeHome,
        api_key_in_env: bool,
        base_url: Option<&str>,
        now_ms: u64,
        limits: &Path,
        sessions: &Path,
    ) -> AccountUsage {
        let (usage, transcripts) = self.claude_read(home, api_key_in_env, base_url, now_ms, limits, sessions);
        // A file last written before the window counts nothing any more.
        self.claude.retain(|p| transcripts.iter().any(|t| t == p));
        usage
    }

    /// [`UsageCache::claude`], and the transcripts it read, leaving the
    /// cache's other files for the caller to forget.
    fn claude_read(
        &mut self,
        home: &ClaudeHome,
        api_key_in_env: bool,
        base_url: Option<&str>,
        now_ms: u64,
        limits: &Path,
        sessions: &Path,
    ) -> (AccountUsage, Vec<PathBuf>) {
        let claude_dir = home.dir.as_path();
        let json = read_json::<ClaudeJson>(&home.json);
        let account = json.oauth_account;
        let helper = read_json::<ClaudeSettings>(&claude_dir.join("settings.json")).api_key_helper.is_some();
        let answers = json.custom_api_key_responses.unwrap_or_default();
        let signed_in = if account.is_some() { Login::Subscription } else { Login::None };
        let mut note = None;
        let login = match (helper, api_key_in_env, !answers.approved.is_empty(), !answers.rejected.is_empty()) {
            // A helper's key is used with no question asked.
            (true, ..) => Login::ApiKey,
            (false, false, ..) => signed_in,
            (false, true, true, false) => Login::ApiKey,
            (false, true, false, true) => {
                note = Some("API key in env, declined".to_string());
                signed_in
            }
            // One key approved and another rejected: which one is in the
            // environment is not something read here.
            (false, true, true, true) if account.is_some() => Login::PlanOrApiKey,
            (false, true, true, true) => Login::ApiKey,
            // Never asked: Claude Code will offer the key, and most say
            // yes. A guess at the next answer.
            (false, true, false, false) => Login::ApiKey,
        };
        let account_id = account.as_ref().map(OauthAccount::id);
        let (plan, email, org) =
            account.map_or((None, None, None), |a| (a.organization_type, a.email_address, a.organization_name));
        let label = claude_label(home.name.as_deref(), org.as_deref(), email.as_deref(), claude_dir);
        // On a plan the list price is not what is paid: no cost, not a cost
        // that reads as a bill.
        let mut totals = Totals::new(now_ms, login == Login::ApiKey);
        let transcripts = claude_transcripts(&claude_dir.join("projects"), now_ms);
        let mut refused: Vec<Rejection> = Vec::new();
        // The windows are the plan's: an API key has none.
        let on_plan = matches!(login, Login::Subscription | Login::PlanOrApiKey);
        // On a plan, what another account used is not this one's. With no
        // plan there is no account to tell apart.
        let current = account_id.as_deref().filter(|_| on_plan);
        for transcript in &transcripts {
            let record = current.and_then(|_| read_session(sessions, transcript_session(transcript)?));
            let ours = |at_ms: u64| match (current, &record) {
                (Some(current), Some(record)) => record.account_at(at_ms).is_none_or(|a| a == current),
                // A session with no record, from before records were kept
                // or with no hook, cannot be told apart: it counts.
                _ => true,
            };
            let Some(replies) = self.claude.read(transcript) else { continue };
            for c in replies.counted.iter().filter(|c| ours(c.at_ms)) {
                totals.add(c.at_ms, c.usage, c.model.as_deref());
            }
            for r in replies.rejected.iter().filter(|r| ours(r.at_ms)) {
                keep_newest(&mut refused, *r);
            }
        }
        let (limits, as_of) =
            if on_plan { plan_limits(snapshot_of(limits, account_id.as_deref()), &refused, now_ms) } else { (Vec::new(), None) };
        let no_limits = on_plan && limits.is_empty();
        let limits_setup =
            no_limits && !crate::claude_integration::status_line_installed(&claude_dir.join("settings.json"));
        let limits_note = no_limits.then(|| no_limits_note(limits_setup));
        let usage = AccountUsage {
            harness: Harness::Claude,
            login,
            // A plan that is not what usage is billed to would mislead.
            plan: plan.filter(|_| matches!(login, Login::Subscription | Login::PlanOrApiKey)),
            email,
            label,
            config_dir: Some(claude_dir.display().to_string()),
            note,
            provider: provider(None, base_url),
            limits,
            as_of,
            limits_note,
            limits_setup,
            in_use: in_use(login, &totals),
            five_hours: totals.five_hours,
            seven_days: totals.seven_days,
        };
        (usage, transcripts)
    }

    /// [`codex_usage`], reading only what changed since the last call.
    pub fn codex(
        &mut self,
        codex_home: &Path,
        is_set: &dyn Fn(&str) -> bool,
        base_url: Option<&str>,
        now_ms: u64,
    ) -> AccountUsage {
        let mut config: CodexConfig = std::fs::read_to_string(codex_home.join("config.toml"))
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default();
        let provider_id = config.model_provider.clone().unwrap_or_else(|| "openai".into());
        let custom = config.model_provider.filter(|id| id != "openai").and_then(|id| config.model_providers.remove(&id));
        let (login, note, provider) = match custom {
            // A proxy in front of OpenAI: Codex signs in to it as to OpenAI.
            Some(p) if p.requires_openai_auth => {
                (codex_login(codex_home, is_set), None, provider(p.name.as_deref(), p.base_url.as_deref()))
            }
            // Codex sends there, with that key, whatever auth.json holds.
            Some(p) => {
                let key = p.env_key.as_deref();
                let login = if key.is_some_and(is_set) { Login::ApiKey } else { Login::None };
                let note = key.filter(|k| !is_set(k)).map(|k| format!("{k} not set"));
                (login, note, provider(p.name.as_deref(), p.base_url.as_deref()))
            }
            None => (codex_login(codex_home, is_set), None, provider(None, base_url)),
        };
        // `pricing` has no OpenAI rates, so never a cost.
        let mut totals = Totals::new(now_ms, false);
        let mut rollouts = Vec::new();
        recent_files(&codex_home.join("sessions"), now_ms, 3, &mut rollouts);
        // By name, which is when each started: on a tie in time, the later
        // rollout's word is the latest.
        rollouts.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
        let mut buckets: Vec<Bucket> = Vec::new();
        let mut any_plan: Option<(u64, String)> = None;
        for rollout in &rollouts {
            let Some(calls) = self.codex.read(rollout) else { continue };
            for c in &calls.counted {
                totals.add(c.at_ms, c.usage, None);
            }
            // Tokens were used whichever provider took them, but limits and
            // a plan are the account's a rollout ran on: one from before a
            // switch of provider is another account's.
            if calls.provider.as_deref().unwrap_or("openai") != provider_id {
                continue;
            }
            for b in &calls.buckets {
                keep_bucket(&mut buckets, b.clone());
            }
            if let Some(p) = calls.plan.clone().filter(|(at, _)| any_plan.as_ref().is_none_or(|(t, _)| at >= t)) {
                any_plan = Some(p);
            }
        }
        self.codex.retain(|p| rollouts.iter().any(|r| r == p));
        let as_of = buckets.iter().map(|b| b.at_ms).max().filter(|&t| t > 0);
        let mut limits = bucket_limits(&buckets);
        // A bucket can come from an older rollout, from before its reset.
        empty_if_reset(&mut limits, now_ms / 1000);
        // The most used first: the one a glance at the account should see.
        limits.sort_by(|a, b| b.used_percent.total_cmp(&a.used_percent));
        // The plan of a line that carried limits, before one that did not.
        let plan = buckets
            .iter()
            .filter(|b| b.plan.is_some())
            .max_by_key(|b| b.at_ms)
            .and_then(|b| b.plan.clone())
            .or(any_plan.map(|(_, p)| p));
        AccountUsage {
            harness: Harness::Codex,
            login,
            plan,
            email: None,
            label: None,
            config_dir: None,
            note,
            provider,
            limits,
            as_of,
            limits_note: None,
            limits_setup: false,
            in_use: in_use(login, &totals),
            five_hours: totals.five_hours,
            seven_days: totals.seven_days,
        }
    }
}

/// Where agy is: on the PATH an interactive shell gives (a Finder-launched
/// app's own has neither Homebrew nor `~/.local/bin`), else in
/// `~/.local/bin`, where its installer puts it.
fn agy_program(home: &Path) -> Option<PathBuf> {
    #[cfg(unix)]
    let path = crate::pty::shell::interactive_path().map(std::ffi::OsString::from);
    #[cfg(not(unix))]
    let path: Option<std::ffi::OsString> = None;
    let path = path.or_else(|| std::env::var_os("PATH")).unwrap_or_default();
    let exts: &[&str] = if cfg!(windows) { &[".exe", ""] } else { &[""] };
    crate::external_editor::find_on_path("agy", &path, exts).or_else(|| {
        exts.iter().map(|ext| home.join(".local").join("bin").join(format!("agy{ext}"))).find(|p| p.is_file())
    })
}

/// Asks `program` (agy) for its quota, with nothing on its stdin and
/// `deadline` to answer. None when it fails, says nothing we read, or
/// waits — for a sign-in, say.
///
/// Its updater is off for this run. `agy usage` may start it, in the
/// background and out of `CREATE_NO_WINDOW`'s reach: on Windows it opens a
/// console window of its own. An agy the person starts is left as they set
/// it. The value is `true` because agy ignores `1`.
fn read_antigravity(program: &Path, deadline: std::time::Duration) -> Option<AccountUsage> {
    let env = [("AGY_CLI_DISABLE_AUTO_UPDATE", "true")];
    let out = crate::gpu::run_with_env(&program.to_string_lossy(), &["usage", "--json"], &env, deadline).ok()?;
    let now_ms = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    antigravity_usage(&out, now_ms)
}

#[derive(Deserialize)]
struct AgyUsage {
    status: Option<String>,
    command: Option<AgyCommand>,
}

#[derive(Deserialize)]
struct AgyCommand {
    data: Option<AgyData>,
}

#[derive(Deserialize)]
struct AgyData {
    #[serde(default)]
    groups: Vec<AgyGroup>,
}

#[derive(Deserialize)]
struct AgyGroup {
    name: Option<String>,
    #[serde(default)]
    buckets: Vec<AgyBucket>,
}

#[derive(Deserialize)]
struct AgyBucket {
    window: Option<String>,
    remaining_fraction: Option<f64>,
    reset_time: Option<String>,
}

/// agy's account from what `agy usage --json` printed, read at `now_ms`:
/// a plan's, with a window for each bucket of each group of models, used
/// by the fraction not left. Its tokens are not counted anywhere Mirador
/// reads. None for an answer that is not a success, or has no bucket.
pub fn antigravity_usage(json: &str, now_ms: u64) -> Option<AccountUsage> {
    let usage: AgyUsage = serde_json::from_str(json).ok()?;
    if usage.status.as_deref() != Some("SUCCESS") {
        return None;
    }
    let groups = usage.command?.data?.groups;
    let named = groups.len() > 1;
    let mut limits: Vec<LimitWindow> = groups
        .iter()
        .flat_map(|g| g.buckets.iter().map(move |b| (g, b)))
        .filter_map(|(g, b)| {
            let left = b.remaining_fraction?.clamp(0.0, 1.0);
            let window = b.window.as_deref().unwrap_or_default();
            let minutes = match window {
                "daily" => 1440,
                "weekly" => 10080,
                "monthly" => 43200,
                _ => 0,
            };
            let name = if minutes > 0 { window_name(minutes) } else { window.to_string() };
            Some(LimitWindow {
                used_percent: (1.0 - left) * 100.0,
                window_minutes: minutes,
                name: match g.name.as_deref().filter(|_| named) {
                    Some(group) => format!("{group} · {name}"),
                    None => name,
                },
                resets_at: b.reset_time.as_deref().and_then(parse_timestamp).map(|ms| ms / 1000),
                limit_reached: left <= 0.0,
            })
        })
        .collect();
    if limits.is_empty() {
        return None;
    }
    limits.sort_by(|a, b| b.used_percent.total_cmp(&a.used_percent));
    Some(AccountUsage {
        harness: Harness::Antigravity,
        login: Login::Subscription,
        plan: None,
        email: None,
        label: None,
        config_dir: None,
        note: None,
        provider: None,
        limits,
        as_of: Some(now_ms),
        limits_note: None,
        limits_setup: false,
        in_use: true,
        five_hours: TokenTotals::default(),
        seven_days: TokenTotals::default(),
    })
}

/// Claude's plan windows: the status line's snapshot, and for each window
/// a refused request where the snapshot says nothing newer about that
/// window; when they were read, the newest of those used. Most used first.
fn plan_limits(snapshot: Option<ClaudeLimits>, refused: &[Rejection], now_ms: u64) -> (Vec<LimitWindow>, Option<u64>) {
    let now_s = now_ms / 1000;
    let (mut limits, snapshot_at) = snapshot.map_or((Vec::new(), None), |s| (s.windows, Some(s.saved_at)));
    let mut as_of = snapshot_at;
    empty_if_reset(&mut limits, now_s);
    for r in refused.iter().filter(|r| r.resets_at > now_s) {
        let known = limits.iter().any(|w| w.window_minutes == r.window_minutes);
        if !known || snapshot_at.is_none_or(|t| r.at_ms > t) {
            limits.retain(|w| w.window_minutes != r.window_minutes);
            limits.push(LimitWindow {
                used_percent: 100.0,
                window_minutes: r.window_minutes,
                name: window_name(r.window_minutes),
                resets_at: Some(r.resets_at),
                limit_reached: true,
            });
            as_of = Some(as_of.map_or(r.at_ms, |t| t.max(r.at_ms)));
        }
    }
    limits.sort_by(|a, b| b.used_percent.total_cmp(&a.used_percent));
    (limits, as_of)
}

/// Empties each window whose reset has passed by `now_s`: what was read
/// about it came before the reset, and its old percentage, shown as
/// current, would say the plan is still that full until the harness says
/// otherwise — for Claude, its next status line; for Codex, its next turn.
fn empty_if_reset(limits: &mut [LimitWindow], now_s: u64) {
    for w in limits.iter_mut().filter(|w| w.resets_at.is_some_and(|at| at <= now_s)) {
        w.used_percent = 0.0;
    }
}

/// Why a Claude plan shows no limits, and what gets them: the status line
/// wrapper, or, once it is there, Claude Code's next reply. The app puts
/// a button beside the first; the CLI has only the words.
fn no_limits_note(needs_setup: bool) -> String {
    if needs_setup {
        "Your plan's limits come from Claude Code's status line, which mira hooks setup wraps.".into()
    } else {
        "Limits appear after Claude Code's next reply.".into()
    }
}

/// Whether an account is worth showing at all: signed in, or with tokens
/// in either window — a key since removed still used them.
fn in_use(login: Login, totals: &Totals) -> bool {
    let tokens = |t: &TokenTotals| t.input + t.cache_write + t.cache_read + t.output;
    login != Login::None || tokens(&totals.five_hours) + tokens(&totals.seven_days) > 0
}

/// Every session transcript under `projects`, and every one of their
/// subagents', last written within seven days of `now_ms`.
fn claude_transcripts(projects: &Path, now_ms: u64) -> Vec<PathBuf> {
    let mut sessions = Vec::new();
    for project in std::fs::read_dir(projects).into_iter().flatten().flatten() {
        recent_files(&project.path(), now_ms, 0, &mut sessions);
    }
    let mut subagents = Vec::new();
    for session in &sessions {
        recent_files(&subagent_dir(session), now_ms, 0, &mut subagents);
    }
    sessions.extend(subagents);
    sessions
}

/// The session a transcript is of: its own name, or for a subagent's,
/// `<session>/subagents/<agent>.jsonl`, its session's.
fn transcript_session(transcript: &Path) -> Option<&str> {
    let parent = transcript.parent()?;
    let named = if parent.file_name()? == "subagents" { parent.parent()?.file_name()? } else { transcript.file_stem()? };
    named.to_str()
}

/// The `.jsonl` files in `dir`, and in its directories `depth` levels
/// down, last written within seven days of `now_ms`.
fn recent_files(dir: &Path, now_ms: u64, depth: u32, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            if depth > 0 {
                recent_files(&path, now_ms, depth - 1, found);
            }
        } else if path.extension().is_some_and(|e| e == "jsonl") {
            let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
            if modified.is_some_and(|m| m.as_millis() as u64 + SEVEN_DAYS_MS >= now_ms) {
                found.push(path);
            }
        }
    }
}

/// Both windows' totals, added up one usage at a time.
struct Totals {
    now_ms: u64,
    five_hours: TokenTotals,
    seven_days: TokenTotals,
}

impl Totals {
    fn new(now_ms: u64, priced: bool) -> Self {
        let empty = TokenTotals { cost: priced.then_some(0.0), ..Default::default() };
        Self { now_ms, five_hours: empty.clone(), seven_days: empty }
    }

    /// `usage` at `at_ms`, costing what `model`'s rates say when known.
    fn add(&mut self, at_ms: u64, usage: Usage, model: Option<&str>) {
        let age = self.now_ms.saturating_sub(at_ms);
        let cost = model.and_then(crate::pricing::rates).map_or(0.0, |rates| crate::pricing::cost(rates, usage));
        for (window, totals) in [(FIVE_HOURS_MS, &mut self.five_hours), (SEVEN_DAYS_MS, &mut self.seven_days)] {
            if age <= window {
                totals.input += usage.input;
                totals.cache_write += usage.cache_write;
                totals.cache_read += usage.cache_read;
                totals.output += usage.output;
                if let Some(total) = &mut totals.cost {
                    *total += cost;
                }
            }
        }
    }
}

/// A line's share of the totals: what it used, and when, and on which
/// model, which prices it.
struct Counted {
    at_ms: u64,
    model: Option<String>,
    usage: Usage,
}

/// A Claude Code transcript's replies. One reply is written as several
/// entries in a row, each repeating its usage, so as in
/// `transcript::Stats` an entry with the last one's message id replaces
/// it rather than adding to it — across reads too, since the last id is
/// kept with the replies.
#[derive(Default)]
struct Replies {
    counted: Vec<Counted>,
    last_id: String,
    /// The newest request the plan refused, for each window it named.
    rejected: Vec<Rejection>,
}

/// Keeps `r` in `list` unless that window already has a newer refusal:
/// one per window, so a refusal for one window never hides another's.
fn keep_newest(list: &mut Vec<Rejection>, r: Rejection) {
    match list.iter_mut().find(|o| o.window_minutes == r.window_minutes) {
        Some(o) if r.at_ms >= o.at_ms => *o = r,
        Some(_) => {}
        None => list.push(r),
    }
}

/// A request Claude's plan refused, as Claude Code logs it with its error:
/// the window that is full, and when it resets (Unix seconds).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Rejection {
    at_ms: u64,
    window_minutes: u64,
    resets_at: u64,
}

/// The refusal an entry carries: `apiErrorParams.rate_limit_info`, or a
/// `quotaLimits` beside it, with `status` "rejected", `rateLimitType`
/// five_hour or seven_day, and `resetsAt`. Not seen in a transcript here;
/// every field optional, as everywhere in this file.
fn rejection(entry: &Value, at_ms: u64) -> Option<Rejection> {
    let params = &entry["apiErrorParams"];
    let info = [&params["rate_limit_info"], &params["quotaLimits"], &entry["quotaLimits"]]
        .into_iter()
        .find(|v| v.is_object())?;
    if info["status"] != "rejected" {
        return None;
    }
    let window_minutes = match info["rateLimitType"].as_str()? {
        "five_hour" => 300,
        "seven_day" => 10080,
        _ => return None,
    };
    Some(Rejection { at_ms, window_minutes, resets_at: epoch_secs(&info["resetsAt"])? })
}

/// A time as Unix seconds: given in seconds, in millis, or as RFC 3339.
fn epoch_secs(v: &Value) -> Option<u64> {
    v.as_u64()
        .map(|n| if n > 1_000_000_000_000 { n / 1000 } else { n })
        .or_else(|| v.as_str().and_then(parse_timestamp).map(|ms| ms / 1000))
}

impl Feed for Replies {
    fn feed(&mut self, line: &str) {
        let Ok(entry) = serde_json::from_str::<Value>(line) else { return };
        let message = &entry["message"];
        // Entries Claude Code adds for itself, left out as Stats does.
        let meta = entry["isMeta"].as_bool() == Some(true);
        if meta || entry["type"] != "assistant" {
            return;
        }
        let Some(at_ms) = entry["timestamp"].as_str().and_then(parse_timestamp) else { return };
        if let Some(r) = rejection(&entry, at_ms) {
            keep_newest(&mut self.rejected, r);
        }
        if !message["usage"].is_object() {
            return;
        }
        let id = message["id"].as_str().unwrap_or("").to_string();
        if !id.is_empty() && id == self.last_id {
            self.counted.pop();
        }
        let model = message["model"].as_str().map(str::to_string);
        self.counted.push(Counted { at_ms, model, usage: usage_of(&message["usage"]) });
        self.last_id = id;
    }
}

/// A Codex rollout's model calls. Its `input_tokens` include the cached
/// ones, which are split out to be counted as cache reads.
#[derive(Default)]
struct Calls {
    counted: Vec<Counted>,
    /// Each limit bucket's newest line that had a window.
    buckets: Vec<Bucket>,
    /// The newest `plan_type` any line gave, and when.
    plan: Option<(u64, String)>,
    /// The `model_provider` its `session_meta` line says it ran on; none
    /// from an older Codex, which ran on OpenAI.
    provider: Option<String>,
}

/// One bucket of Codex's limits as its newest line with a window gave it:
/// its `limit_id` (None for a line without one, a bucket of its own), its
/// windows, the plan, and the line's time (0 when it had none).
#[derive(Debug, Clone, PartialEq)]
struct Bucket {
    id: Option<String>,
    at_ms: u64,
    windows: Vec<LimitWindow>,
    plan: Option<String>,
}

/// Keeps `b` unless its bucket already has a newer line.
fn keep_bucket(list: &mut Vec<Bucket>, b: Bucket) {
    match list.iter_mut().find(|o| o.id == b.id) {
        Some(o) if b.at_ms >= o.at_ms => *o = b,
        Some(_) => {}
        None => list.push(b),
    }
}

/// Every bucket's windows. A window length two
/// buckets both carry is named by its bucket ("premium 30 days"), but for
/// `codex`, the main one.
fn bucket_limits(buckets: &[Bucket]) -> Vec<LimitWindow> {
    let all = buckets.iter().flat_map(|b| b.windows.iter().map(move |w| (b.id.as_deref(), w)));
    let shared = |minutes: u64| buckets.iter().filter(|b| b.windows.iter().any(|w| w.window_minutes == minutes)).count() > 1;
    let limits: Vec<LimitWindow> = all
        .map(|(id, w)| match id {
            Some(id) if id != "codex" && shared(w.window_minutes) => LimitWindow { name: format!("{id} {}", w.name), ..w.clone() },
            _ => w.clone(),
        })
        .collect();
    limits
}

impl Feed for Calls {
    fn feed(&mut self, line: &str) {
        let Ok(entry) = serde_json::from_str::<Value>(line) else { return };
        let p = &entry["payload"];
        if entry["type"] == "session_meta" {
            self.provider = p["model_provider"].as_str().map(str::to_string);
            return;
        }
        if entry["type"] != "event_msg" || p["type"] != "token_count" {
            return;
        }
        let time = entry["timestamp"].as_str().and_then(parse_timestamp);
        let limits = &p["rate_limits"];
        if limits.is_object() {
            let plan = limits["plan_type"].as_str().map(str::to_string);
            let at_ms = time.unwrap_or(0);
            if let Some(plan) = plan.clone().filter(|_| self.plan.as_ref().is_none_or(|(t, _)| at_ms >= *t)) {
                self.plan = Some((at_ms, plan));
            }
            // A line for a bucket with no window says nothing about it.
            let windows: Vec<LimitWindow> = ["primary", "secondary"].iter().filter_map(|w| limit_window(&limits[w])).collect();
            if !windows.is_empty() {
                let id = limits["limit_id"].as_str().map(str::to_string);
                keep_bucket(&mut self.buckets, Bucket { id, at_ms, windows, plan });
            }
        }
        let last = &p["info"]["last_token_usage"];
        if !last.is_object() {
            return;
        }
        let Some(at_ms) = time else { return };
        let n = |key: &str| last[key].as_u64().unwrap_or(0);
        let usage = Usage {
            input: n("input_tokens").saturating_sub(n("cached_input_tokens")),
            cache_write: n("cache_write_input_tokens"),
            cache_read: n("cached_input_tokens"),
            output: n("output_tokens"),
        };
        self.counted.push(Counted { at_ms, model: None, usage });
    }
}

fn limit_window(w: &Value) -> Option<LimitWindow> {
    let window_minutes = w["window_minutes"].as_u64()?;
    Some(LimitWindow {
        used_percent: w["used_percent"].as_f64()?,
        window_minutes,
        name: window_name(window_minutes),
        resets_at: w["resets_at"].as_u64(),
        limit_reached: false,
    })
}

/// `ms` (Unix millis) as a time of day on this machine's clock: `14:52`.
/// Windows has no `localtime_r` here, so it says the time in UTC.
pub fn local_clock(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    #[cfg(unix)]
    {
        // `as _`, not `as libc::time_t`: the libc crate deprecates that
        // name on musl, the Linux CLI's target, ahead of a size change.
        let t = secs as _;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers are to locals that outlive the call.
        if !unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
            return format!("{:02}:{:02}", tm.tm_hour, tm.tm_min);
        }
    }
    let day = secs.rem_euclid(86_400);
    format!("{:02}:{:02} UTC", day / 3600, day % 3600 / 60)
}

/// A limit window by its length, as the plans name theirs: `5h`,
/// `weekly`, `30 days`, else its minutes.
pub fn window_name(minutes: u64) -> String {
    match minutes {
        300 => "5h".to_string(),
        10080 => "weekly".to_string(),
        43200 => "30 days".to_string(),
        m => format!("{m}m"),
    }
}

/// Claude Code's plan windows, as its status line last saw them.
///
/// Claude Code writes its limits nowhere on disk, but since 2.1.80 it
/// pipes them to the `statusLine` command, as `rate_limits.five_hour` and
/// `rate_limits.seven_day`, each `{used_percentage, resets_at}` — on a
/// Pro, Max or Ultra plan, after the first response, either window
/// possibly absent. `mira claude-statusline`, put in front of the user's
/// own status line, keeps the last of them in this snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClaudeLimits {
    pub windows: Vec<LimitWindow>,
    /// Unix millis of the status line that carried them.
    pub saved_at: u64,
    /// The account they are of, as [`claude_account_id`] names it; None
    /// on an API key, or in a snapshot from before accounts were kept.
    #[serde(default)]
    pub account: Option<String>,
}

/// Where the snapshot of the account in `config_dir` is kept: None, or
/// an empty one, for the one Claude Code runs on with no
/// `CLAUDE_CONFIG_DIR`. The status line writing it passes the variable as
/// it finds it, and the app reading it the directory it reads the
/// account from: both come through here, so a `~` or a trailing
/// separator on either side is the same file.
pub fn claude_limits_path_for(config_dir: Option<&Path>) -> PathBuf {
    let (home, dir) = home_and_expanded(config_dir);
    limits_file(&crate::session::data_dir(), &home.join(".claude"), dir.as_deref())
}

/// The `.claude.json` of the account in `config_dir`, as Claude Code
/// reads it and [`claude_homes`] does: in the directory when one is set,
/// else in the home directory.
pub fn claude_json_for(config_dir: Option<&Path>) -> PathBuf {
    match home_and_expanded(config_dir) {
        (_, Some(dir)) => dir.join(".claude.json"),
        (home, None) => home.join(".claude.json"),
    }
}

/// Where the session records of the account in `config_dir` are kept,
/// read the same way as [`claude_limits_path_for`].
pub fn claude_sessions_dir_for(config_dir: Option<&Path>) -> PathBuf {
    let (home, dir) = home_and_expanded(config_dir);
    sessions_dir(&crate::session::data_dir(), &home.join(".claude"), dir.as_deref())
}

/// The home directory, and `config_dir` with its `~` expanded: None for
/// none or an empty one.
fn home_and_expanded(config_dir: Option<&Path>) -> (PathBuf, Option<PathBuf>) {
    let home = crate::config::home_dir().map(PathBuf::from).unwrap_or_default();
    let expanded = config_dir
        .and_then(|d| crate::config::expand_tilde(d.to_string_lossy().trim()))
        .map(PathBuf::from);
    (home, expanded)
}

/// The snapshot for `config_dir` in `data_dir`. The default account,
/// `default_dir`, keeps `claude-limits.json`, the one file there was
/// before there were accounts, so a snapshot from then still shows; any
/// other directory a file named by a hash of its path, so one account's
/// limits never show on another's row.
fn limits_file(data_dir: &Path, default_dir: &Path, config_dir: Option<&Path>) -> PathBuf {
    match dir_hash(default_dir, config_dir) {
        None => data_dir.join("claude-limits.json"),
        Some(hash) => data_dir.join(format!("claude-limits-{hash}.json")),
    }
}

/// A name for `config_dir` that is stable across runs: None for the
/// default account, `default_dir`, else a hash of its path.
fn dir_hash(default_dir: &Path, config_dir: Option<&Path>) -> Option<String> {
    let dir = config_dir.filter(|d| !same_dir(d, default_dir))?;
    // FNV-1a over the path as written, components rejoined so a trailing
    // separator does not make another name. Stable across runs, unlike
    // std's hasher.
    let key: PathBuf = dir.components().collect();
    let hash = key.to_string_lossy().bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    Some(format!("{hash:016x}"))
}

/// The plan windows in a status line's JSON, five hours first; none for
/// input that does not parse or carries no `rate_limits`. `resets_at` is
/// read as Unix seconds, or as an RFC 3339 time.
pub fn statusline_windows(input: &[u8]) -> Vec<LimitWindow> {
    let Ok(json) = serde_json::from_slice::<Value>(input) else { return Vec::new() };
    let limits = &json["rate_limits"];
    [("five_hour", 300), ("seven_day", 10080)]
        .into_iter()
        .filter_map(|(key, window_minutes)| {
            let w = &limits[key];
            Some(LimitWindow {
                used_percent: w["used_percentage"].as_f64()?,
                window_minutes,
                name: window_name(window_minutes),
                resets_at: epoch_secs(&w["resets_at"]),
                limit_reached: false,
            })
        })
        .collect()
}

/// Keeps the windows in `input` as the snapshot at `path`, of `account`,
/// when it has any; otherwise the snapshot there stays as it was. Written
/// to a file of this process's own and renamed over the snapshot, so a
/// reader never sees half of one and two sessions writing at once never
/// share a file.
pub fn save_claude_limits(path: &Path, input: &[u8], now_ms: u64, account: Option<&str>) -> std::io::Result<bool> {
    let windows = statusline_windows(input);
    if windows.is_empty() {
        return Ok(false);
    }
    let limits = ClaudeLimits { windows, saved_at: now_ms, account: account.map(str::to_string) };
    let bytes = serde_json::to_vec(&limits)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(true)
}

/// Keeps the limits in a status line's `input` as the snapshot at
/// `snapshot`, when the session drawing it is on the account
/// `claude_json` names now. Every session on a config directory draws
/// one, and the newest is written, but sessions keep the account they
/// started on: after a `/login` elsewhere, the ones still running carry
/// the old account's limits, and must not overwrite the new one's. Which
/// account a session is on is kept in `sessions` ([`session_account`]).
///
/// With no plan signed in (an API key, or signed out) there is no
/// account to tell apart, and the snapshot is written untagged. An input
/// with no `session_id` cannot be told apart from another session's, so
/// it is taken to be on the current account, as every snapshot was before.
pub fn save_statusline_limits(
    snapshot: &Path,
    claude_json: &Path,
    sessions: &Path,
    input: &[u8],
    now_ms: u64,
) -> std::io::Result<bool> {
    let Some(current) = claude_account_id(claude_json) else {
        return save_claude_limits(snapshot, input, now_ms, None);
    };
    let json = serde_json::from_slice::<Value>(input).unwrap_or_default();
    if let Some(session_id) = json["session_id"].as_str() {
        // Read only what is that session's own transcript, as hooks do.
        let transcript = json["transcript_path"]
            .as_str()
            .map(Path::new)
            .filter(|p| crate::transcript::is_transcript_of(p, session_id));
        if session_account(sessions, session_id, &current, transcript, now_ms)? != current {
            return Ok(false);
        }
    }
    save_claude_limits(snapshot, input, now_ms, Some(&current))
}

/// The snapshot at `path` when it is `account`'s: one of another account
/// was drawn before a `/login`, and is not this one's. One with no
/// account is from before accounts were kept, and is shown: the next
/// status line replaces it with one that says.
fn snapshot_of(path: &Path, account: Option<&str>) -> Option<ClaudeLimits> {
    read_claude_limits(path).filter(|s| s.account.is_none() || s.account.as_deref() == account)
}

/// The snapshot at `path`, if there is one that parses.
pub fn read_claude_limits(path: &Path) -> Option<ClaudeLimits> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Which account a Claude Code session draws its status line for.
///
/// The limits snapshot is the newest status line's, and every session
/// on a config directory writes it. After a `/login` to another account,
/// the sessions still running keep the old one — Claude Code reads
/// `.claude.json` once, when it starts — and their status lines carry
/// the old account's limits. So each session is tied to an account: the
/// one `.claude.json` names when it is first seen (its start, or its
/// first status line, which draws at its start), until a `/login` in its
/// own transcript moves it to the account `.claude.json` names then.
///
/// One file per session, so status lines drawn at once never race on a
/// shared one: `<data dir>/claude-sessions/<config dir>/<session>.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionRecord {
    /// Which account the session was on from when, oldest first.
    pub ties: Vec<SessionTie>,
    /// How far the transcript has been read for a `/login`, in bytes.
    pub read_to: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionTie {
    pub at_ms: u64,
    pub account: String,
}

impl SessionRecord {
    /// The account the session was on at `at_ms`: before its first tie,
    /// the first, since that is the account it started on.
    pub fn account_at(&self, at_ms: u64) -> Option<&str> {
        let tie = self.ties.iter().rev().find(|t| t.at_ms <= at_ms).or(self.ties.first())?;
        Some(&tie.account)
    }

    fn tie(&mut self, account: &str, now_ms: u64) {
        if self.ties.last().map(|t| t.account.as_str()) != Some(account) {
            self.ties.push(SessionTie { at_ms: now_ms, account: account.to_string() });
        }
    }
}

/// The account `.claude.json` at `json` is signed in to: its user and
/// organization, since a plan's limits are the pair's. By id, else by
/// email and organization name for a file that has no ids; None when it
/// holds no plan's sign-in.
pub fn claude_account_id(json: &Path) -> Option<String> {
    read_json::<ClaudeJson>(json).oauth_account.as_ref().map(OauthAccount::id)
}

impl OauthAccount {
    fn id(&self) -> String {
        match (&self.account_uuid, &self.organization_uuid) {
            (Some(user), Some(org)) => format!("{user}/{org}"),
            _ => format!(
                "{}/{}",
                self.email_address.as_deref().unwrap_or_default(),
                self.organization_name.as_deref().unwrap_or_default()
            ),
        }
    }
}

/// The records of the sessions on `config_dir`: the default account's
/// under a plain name, any other's under the hash its limits file has.
fn sessions_dir(data_dir: &Path, default_dir: &Path, config_dir: Option<&Path>) -> PathBuf {
    let name = dir_hash(default_dir, config_dir).unwrap_or_else(|| "default".to_string());
    data_dir.join("claude-sessions").join(name)
}

/// The record file of `session_id` in `dir`. The id comes from what
/// Claude Code pipes in, so anything but a plain file name is refused.
fn session_file(dir: &Path, session_id: &str) -> std::io::Result<PathBuf> {
    let plain = !session_id.is_empty()
        && session_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !plain {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a session id"));
    }
    Ok(dir.join(format!("{session_id}.json")))
}

/// The record of `session_id` in `dir`, if there is one that parses.
pub fn read_session(dir: &Path, session_id: &str) -> Option<SessionRecord> {
    serde_json::from_slice(&std::fs::read(session_file(dir, session_id).ok()?).ok()?).ok()
}

/// Ties `session_id` to `account` from `now_ms`, when it is a session
/// starting or resuming: it runs on what `.claude.json` names as its
/// process starts. Resumed on the account it was on, nothing is added.
/// Its transcript, `transcript_len` bytes now, holds nothing newer to
/// read for a `/login`.
pub fn tie_session(
    dir: &Path,
    session_id: &str,
    account: &str,
    now_ms: u64,
    transcript_len: u64,
) -> std::io::Result<()> {
    let path = session_file(dir, session_id)?;
    let mut record = read_session(dir, session_id).unwrap_or_default();
    record.tie(account, now_ms);
    record.read_to = transcript_len;
    write_session(&path, &record, now_ms)
}

/// Ties the session a `SessionStart` hook's `payload` is about to the
/// account `claude_json` names now, when it starts a process: `startup`,
/// or `resume` — a session resumed after a `/login` elsewhere keeps its id
/// but runs on the new account, which a new process reads as it starts.
/// Not `clear` or `compact`: those go on in the same process, on the
/// account it had, and a session left on the old one must stay there.
/// Nothing with no plan signed in. Whether a tie was written.
pub fn tie_started_session(claude_json: &Path, sessions: &Path, payload: &[u8], now_ms: u64) -> std::io::Result<bool> {
    let json = serde_json::from_slice::<Value>(payload).unwrap_or_default();
    let (Some(session_id), Some("startup" | "resume")) = (json["session_id"].as_str(), json["source"].as_str()) else {
        return Ok(false);
    };
    let Some(account) = claude_account_id(claude_json) else { return Ok(false) };
    // A transcript not the session's own is not measured: read from its
    // start instead, any `/login` there ties it again to the account it
    // was just tied to.
    let transcript_len = json["transcript_path"]
        .as_str()
        .map(Path::new)
        .filter(|p| crate::transcript::is_transcript_of(p, session_id))
        .and_then(|p| std::fs::metadata(p).ok())
        .map_or(0, |m| m.len());
    tie_session(sessions, session_id, &account, now_ms, transcript_len)?;
    Ok(true)
}

/// The account `session_id` is on now, `.claude.json` naming
/// `current_account`. A session seen for the first time is on it. One
/// tied to another stays there unless its transcript has a `/login`
/// since it was last read — the session that signs in moves to the new
/// account; the others do not. Each call reads what was appended since
/// the last, even on the account it is on already: a `/login` that
/// changed nothing is read then, and never mistaken later for one that
/// switched.
pub fn session_account(
    dir: &Path,
    session_id: &str,
    current_account: &str,
    transcript: Option<&Path>,
    now_ms: u64,
) -> std::io::Result<String> {
    let path = session_file(dir, session_id)?;
    let Some(mut record) = read_session(dir, session_id) else {
        let mut record = SessionRecord::default();
        record.tie(current_account, now_ms);
        record.read_to = transcript.and_then(|t| std::fs::metadata(t).ok()).map_or(0, |m| m.len());
        write_session(&path, &record, now_ms)?;
        return Ok(current_account.to_string());
    };
    if let Some(transcript) = transcript {
        let (logged_in, read_to) = login_since(transcript, record.read_to);
        if logged_in {
            record.tie(current_account, now_ms);
        }
        if logged_in || read_to != record.read_to {
            record.read_to = read_to;
            write_session(&path, &record, now_ms)?;
        }
    }
    Ok(record.account_at(now_ms).unwrap_or(current_account).to_string())
}

/// Whether the transcript has a `/login` after byte `from`, and how far
/// it was read: to its last whole line, so a line half written is read
/// whole next time. One shorter than `from` was rewritten, and is read
/// from its start.
fn login_since(transcript: &Path, from: u64) -> (bool, u64) {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(transcript) else { return (false, from) };
    let len = file.metadata().map_or(0, |m| m.len());
    let from = if len < from { 0 } else { from };
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(from)).is_err() || file.read_to_end(&mut bytes).is_err() {
        return (false, from);
    }
    let whole = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    let logged_in = String::from_utf8_lossy(&bytes[..whole]).lines().any(is_login);
    (logged_in, from + whole as u64)
}

/// Claude Code's record of `/login` run in a session: a `system` line
/// of subtype `local_command` whose content names the command.
fn is_login(line: &str) -> bool {
    if !line.contains("/login") {
        return false;
    }
    let Ok(entry) = serde_json::from_str::<Value>(line) else { return false };
    entry["type"] == "system"
        && entry["subtype"] == "local_command"
        && entry["content"].as_str().is_some_and(|c| c.contains("<command-name>/login</command-name>"))
}

/// Writes `record` to `path` as the snapshot is written: to a file of
/// this process's own, renamed over it. Creating a record also deletes
/// those not written for a week: an active session's transcript grows,
/// so its record is written as it is read.
fn write_session(path: &Path, record: &SessionRecord, now_ms: u64) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    if !path.exists() {
        prune_sessions(dir, now_ms);
    }
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(record)?)?;
    std::fs::rename(&tmp, path)
}

fn prune_sessions(dir: &Path, now_ms: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64);
        if modified.is_some_and(|ms| ms + SEVEN_DAYS_MS < now_ms) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What agy 1.5.24 printed, its long descriptions shortened.
    const AGY_USAGE: &str = r#"{"conversation_id":"","status":"SUCCESS","response":"Gemini Models\tWeekly Limit Remaining\t98%\t2026-12-11T18:22:30Z\n","duration_seconds":0,"num_turns":0,"usage":{"input_tokens":0,"output_tokens":0,"thinking_tokens":0,"cache_read_tokens":0,"total_tokens":0},"command":{"name":"usage","data":{"description":"Within each group, models share a weekly limit.","groups":[{"name":"Gemini Models","description":"Models within this group: Gemini 4 Hydrogen","buckets":[{"id":"gemini-weekly","name":"Weekly Limit Remaining","description":"You have used some of your weekly limit.","window":"weekly","remaining_fraction":0.75,"reset_time":"2026-12-11T18:22:30Z"}]}]}}}"#;

    #[test]
    fn reads_agy_s_quota_as_a_weekly_window() {
        let usage = antigravity_usage(AGY_USAGE, 42).unwrap();
        assert_eq!((usage.harness, usage.login, usage.in_use, usage.as_of), (Harness::Antigravity, Login::Subscription, true, Some(42)));
        assert_eq!(
            usage.limits,
            [LimitWindow {
                used_percent: 25.0,
                window_minutes: 10080,
                name: "weekly".into(),
                resets_at: parse_timestamp("2026-12-11T18:22:30Z").map(|ms| ms / 1000),
                limit_reached: false,
            }]
        );
        assert_eq!(usage.limits[0].resets_at, Some(1_797_013_350));
        // Spent: reached. Two groups: each window says whose it is.
        let spent = AGY_USAGE.replace("0.75", "0").replace("]}]}}}", "]},{\"name\":\"Claude Models\",\"buckets\":[{\"window\":\"weekly\",\"remaining_fraction\":0.5}]}]}}}");
        let usage = antigravity_usage(&spent, 0).unwrap();
        let names: Vec<(&str, bool)> = usage.limits.iter().map(|w| (w.name.as_str(), w.limit_reached)).collect();
        assert_eq!(names, [("Gemini Models · weekly", true), ("Claude Models · weekly", false)]);
    }

    #[test]
    fn an_answer_that_is_no_quota_is_no_account() {
        assert_eq!(antigravity_usage(&AGY_USAGE.replace("SUCCESS", "ERROR"), 0), None);
        assert_eq!(antigravity_usage(r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[]}}}"#, 0), None);
        assert_eq!(antigravity_usage("Waiting for authentication (timeout 60s)...", 0), None);
        assert_eq!(antigravity_usage("", 0), None);
    }

    /// The program is asked with nothing on its stdin, and one that waits
    /// is killed at the deadline.
    #[cfg(unix)]
    #[test]
    fn asks_agy_and_gives_up_on_one_that_waits() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("mira-agy-usage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, body: &str| {
            let path = dir.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        let json = dir.join("usage.json");
        std::fs::write(&json, AGY_USAGE).unwrap();
        let answers = script("agy", &format!("[ \"$*\" = \"usage --json\" ] && cat '{}'", json.display()));
        let deadline = std::time::Duration::from_secs(5);
        assert_eq!(read_antigravity(&answers, deadline).map(|u| u.limits.len()), Some(1));
        let waits = script("waits", "echo 'Waiting for authentication (timeout 60s)...'; read code; sleep 30");
        let started = std::time::Instant::now();
        assert_eq!(read_antigravity(&waits, std::time::Duration::from_millis(300)), None);
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Asking for the quota does not start agy's updater, which opens a
    /// console window on Windows: this agy answers only with it off.
    #[test]
    fn asks_agy_with_its_updater_off() {
        let dir = std::env::temp_dir().join(format!("mira-agy-updater-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Found next to the script, so no temp path is read as script text.
        std::fs::write(dir.join("usage.json"), AGY_USAGE).unwrap();
        #[cfg(windows)]
        let agy = {
            let path = dir.join("agy.cmd");
            let body = "@if \"%AGY_CLI_DISABLE_AUTO_UPDATE%\"==\"true\" type \"%~dp0usage.json\"\r\n";
            std::fs::write(&path, body).unwrap();
            path
        };
        #[cfg(unix)]
        let agy = {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.join("agy");
            let body = "#!/bin/sh\n[ \"$AGY_CLI_DISABLE_AUTO_UPDATE\" = true ] && cat \"$(dirname \"$0\")/usage.json\"\n";
            std::fs::write(&path, body).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        let usage = read_antigravity(&agy, std::time::Duration::from_secs(5));
        assert_eq!(usage.map(|u| u.limits.len()), Some(1));
        let _ = std::fs::remove_dir_all(&dir);
    }
    use std::io::Write;

    /// A snapshot path with nothing there: the tests never read the real one.
    /// An environment with no variable set.
    fn unset(_: &str) -> bool {
        false
    }

    /// An environment with only `OPENAI_API_KEY` set.
    fn openai_key(name: &str) -> bool {
        name == "OPENAI_API_KEY"
    }

    fn no_sessions() -> PathBuf {
        std::env::temp_dir().join(format!("mira-usage-{}-none/sessions", std::process::id()))
    }

    fn no_snapshot() -> PathBuf {
        std::env::temp_dir().join(format!("mira-usage-{}-none/claude-limits.json", std::process::id()))
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mira-usage-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, rel: &str, text: &str) -> PathBuf {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    /// When the tests' windows end: 2026-11-02T12:00:00Z.
    fn now() -> u64 {
        parse_timestamp("2026-11-02T12:00:00.000Z").unwrap()
    }

    /// `write`, last modified at `ms`: the windows go by the file's time,
    /// not the clock the test runs at.
    fn write_at(dir: &Path, rel: &str, text: &str, ms: u64) -> PathBuf {
        let path = write(dir, rel, text);
        let at = UNIX_EPOCH + std::time::Duration::from_millis(ms);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(at).unwrap();
        path
    }

    const DAY_MS: u64 = 24 * 3600 * 1000;

    fn reply(at: &str, id: &str, model: &str, input: u64, output: u64) -> String {
        serde_json::json!({
            "type": "assistant",
            "timestamp": at,
            "message": { "id": id, "model": model, "usage": { "input_tokens": input, "output_tokens": output } },
        })
        .to_string()
    }

    /// A session an hour ago (one reply written as two entries) and two
    /// days ago (a model with no price), an entry Claude Code added for
    /// itself (`isMeta`), a reply too old for either window,
    /// a subagent's reply, and a file last written eight days ago.
    fn claude_projects(dir: &Path) {
        let session = [
            reply("2026-11-02T11:00:00.000Z", "msg_a", "claude-opus-5-5", 100, 1),
            reply("2026-11-02T11:00:01.000Z", "msg_a", "claude-opus-5-5", 100, 10),
            reply("2026-10-31T12:00:00.000Z", "msg_b", "claude-unknown-9", 1000, 0),
            reply("2026-10-25T12:00:00.000Z", "msg_c", "claude-opus-5-5", 9999, 0),
            r#"{"type":"user","timestamp":"2026-11-02T11:00:02.000Z","message":{"content":"hi"}}"#.into(),
            r#"{"type":"assistant","isMeta":true,"timestamp":"2026-11-02T11:00:03.000Z","message":{"id":"msg_m","model":"claude-opus-5-5","usage":{"input_tokens":3333}}}"#.into(),
        ]
        .join("\n");
        write_at(dir, "projects/-repo/s1.jsonl", &session, now());
        let subagent = reply("2026-11-02T11:30:00.000Z", "msg_d", "claude-opus-5-5", 5, 0);
        // Every line ends: a line still being written is not counted yet.
        write_at(dir, "projects/-repo/s1/subagents/agent-x.jsonl", &format!("{subagent}\n"), now());
        let old = reply("2026-11-02T11:00:00.000Z", "msg_e", "claude-opus-5-5", 7777, 0);
        write_at(dir, "projects/-repo/old.jsonl", &old, now() - 8 * DAY_MS);
    }

    #[test]
    fn claude_totals_count_each_reply_once_by_its_own_time() {
        let dir = temp_dir("claude-totals");
        claude_projects(&dir);
        let usage = claude_usage(&ClaudeHome::new(&write(&dir, ".claude.json", OAUTH), &dir), false, None, now(), &no_snapshot(), &no_sessions());
        let (five, seven) = (&usage.five_hours, &usage.seven_days);
        // The repeated reply at its last entry's usage, and the subagent's.
        assert_eq!((five.input, five.output), (105, 10));
        // Plus the reply two days ago; not the one eight days ago, nor the
        // old file's.
        assert_eq!((seven.input, seven.output), (1105, 10));
        // On a plan, no dollars.
        assert_eq!((five.cost, seven.cost), (None, None));
    }

    #[test]
    fn claude_totals_on_an_api_key_cost_the_priced_replies() {
        let dir = temp_dir("claude-cost");
        claude_projects(&dir);
        let usage = claude_usage(&ClaudeHome::new(&write(&dir, ".claude.json", OAUTH), &dir), true, None, now(), &no_snapshot(), &no_sessions());
        let opus = crate::pricing::rates("claude-opus-5-5").unwrap();
        let priced = crate::pricing::cost(opus, Usage { input: 105, output: 10, ..Default::default() });
        // The unknown model's tokens are counted, with no cost.
        assert_eq!(usage.seven_days.input, 1105);
        for cost in [usage.five_hours.cost, usage.seven_days.cost] {
            assert!((cost.unwrap() - priced).abs() < 1e-12, "{cost:?}");
        }
    }

    #[test]
    fn codex_totals_add_up_each_model_call() {
        let dir = temp_dir("codex-totals");
        let count = |at: &str, input: u64, cached: u64, output: u64| {
            serde_json::json!({
                "timestamp": at,
                "type": "event_msg",
                "payload": { "type": "token_count", "info": { "last_token_usage": {
                    "input_tokens": input, "cached_input_tokens": cached, "output_tokens": output,
                } } },
            })
            .to_string()
        };
        let rollout = [
            count("2026-11-02T11:00:00.000Z", 1000, 600, 50),
            r#"{"timestamp":"2026-11-02T11:00:01.000Z","type":"event_msg","payload":{"type":"token_count","info":null}}"#.into(),
            count("2026-11-02T06:00:00.000Z", 200, 0, 20),
            count("2026-10-25T12:00:00.000Z", 9999, 0, 0),
        ]
        .join("\n");
        write_at(&dir, "sessions/2026/11/02/rollout-2026-11-02T06-00-00-a.jsonl", &rollout, now());
        let old = count("2026-11-02T11:00:00.000Z", 7777, 0, 0);
        write_at(&dir, "sessions/2026/10/20/rollout-2026-10-20T06-00-00-b.jsonl", &old, now() - 8 * DAY_MS);
        let usage = codex_usage(&dir, &unset, None, now());
        let five = &usage.five_hours;
        assert_eq!((five.input, five.cache_read, five.output, five.cost), (400, 600, 50, None));
        let seven = &usage.seven_days;
        assert_eq!((seven.input, seven.cache_read, seven.output, seven.cost), (600, 600, 70, None));
    }

    const OAUTH: &str = r#"{"oauthAccount":{"billingType":"stripe_subscription","organizationType":"claude_max",
        "userRateLimitTier":null,"emailAddress":"dev@example.com"}}"#;

    /// One session's five-hour input, read through `cache`.
    fn input_5h(cache: &mut UsageCache, dir: &Path, now_ms: u64) -> (u64, u64) {
        let usage = cache.claude(&ClaudeHome::new(&dir.join(".claude.json"), dir), false, None, now_ms, &no_snapshot(), &no_sessions());
        (usage.five_hours.input, usage.seven_days.input)
    }

    #[test]
    fn a_second_read_counts_only_what_was_appended() {
        let dir = temp_dir("cache-append");
        let path = dir.join("projects/-repo/s1.jsonl");
        let first = reply("2026-11-02T11:00:00.000Z", "msg_a", "claude-opus-5-5", 100, 0);
        write_at(&dir, "projects/-repo/s1.jsonl", &format!("{first}\n"), now());
        let mut cache = UsageCache::default();
        assert_eq!(input_5h(&mut cache, &dir, now()), (100, 100));
        let read = cache.claude.consumed(&path).unwrap();

        // A new reply, and another entry of it repeating its usage: the
        // repeat replaces it, though the two came in different reads.
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "{}", reply("2026-11-02T11:30:00.000Z", "msg_b", "claude-opus-5-5", 20, 0)).unwrap();
        assert_eq!(input_5h(&mut cache, &dir, now()), (120, 120));
        writeln!(file, "{}", reply("2026-11-02T11:30:01.000Z", "msg_b", "claude-opus-5-5", 25, 0)).unwrap();
        assert_eq!(input_5h(&mut cache, &dir, now()), (125, 125));
        // Read on from where it stopped, not from the start.
        assert!(cache.claude.consumed(&path).unwrap() > read);
    }

    #[test]
    fn a_rewritten_transcript_is_counted_again() {
        let dir = temp_dir("cache-shrunk");
        let two = [
            reply("2026-11-02T11:00:00.000Z", "msg_a", "claude-opus-5-5", 100, 0),
            reply("2026-11-02T11:10:00.000Z", "msg_b", "claude-opus-5-5", 200, 0),
        ]
        .join("\n");
        write_at(&dir, "projects/-repo/s1.jsonl", &format!("{two}\n"), now());
        let mut cache = UsageCache::default();
        assert_eq!(input_5h(&mut cache, &dir, now()), (300, 300));
        let one = reply("2026-11-02T11:20:00.000Z", "msg_c", "claude-opus-5-5", 7, 0);
        write_at(&dir, "projects/-repo/s1.jsonl", &format!("{one}\n"), now());
        assert_eq!(input_5h(&mut cache, &dir, now()), (7, 7));
    }

    #[test]
    fn a_reply_leaves_the_windows_as_time_passes_without_a_new_read() {
        let dir = temp_dir("cache-ages");
        let lines = [
            reply("2026-10-26T15:00:00.000Z", "msg_a", "claude-opus-5-5", 1000, 0),
            reply("2026-11-02T11:00:00.000Z", "msg_b", "claude-opus-5-5", 10, 0),
        ]
        .join("\n");
        let path = write_at(&dir, "projects/-repo/s1.jsonl", &format!("{lines}\n"), now());
        let mut cache = UsageCache::default();
        assert_eq!(input_5h(&mut cache, &dir, now()), (10, 1010));
        let read = cache.claude.consumed(&path);
        // Six hours on: the newer reply is out of five hours, the older
        // one out of seven days, and nothing more was read.
        assert_eq!(input_5h(&mut cache, &dir, now() + 6 * 3600 * 1000), (0, 10));
        assert_eq!(cache.claude.consumed(&path), read);
        // Eight days on, the file itself is too old and is forgotten.
        assert_eq!(input_5h(&mut cache, &dir, now() + 8 * DAY_MS), (0, 0));
        assert_eq!(cache.claude.consumed(&path), None);
    }

    /// A config directory signed in to `org`'s plan `plan` as `email`,
    /// with one reply of `input` tokens an hour ago.
    fn account(name: &str, plan: &str, org: &str, email: &str, input: u64) -> ClaudeHome {
        let dir = temp_dir(name);
        let json = serde_json::json!({ "oauthAccount": {
            "organizationType": plan, "organizationName": org, "emailAddress": email,
        } });
        write(&dir, ".claude.json", &json.to_string());
        let line = reply("2026-11-02T11:00:00.000Z", &format!("msg_{name}"), "claude-opus-5-5", input, 0);
        write_at(&dir, "projects/-repo/s1.jsonl", &format!("{line}\n"), now());
        ClaudeHome::new(&dir.join(".claude.json"), &dir)
    }

    #[test]
    fn two_config_dirs_are_two_accounts_each_with_its_own_plan_and_totals() {
        let work = account("acct-work", "claude_team", "Acme Corp", "me@acme.example", 300);
        let mine = account("acct-mine", "claude_max", "me@mail.example's Organization", "me@mail.example", 40);
        let data = temp_dir("acct-data");
        let limits = |dir: &Path| limits_file(&data, &std::env::temp_dir().join("nowhere/.claude"), Some(dir));
        let paths = |dir: &Path| (limits(dir), no_sessions());
        let homes = [work.clone(), mine.clone()];
        let files = homes.each_ref().map(|h| h.dir.join("projects/-repo/s1.jsonl"));
        let mut cache = UsageCache::default();
        for _ in 0..2 {
            let rows = cache.claudes(&homes, false, None, now(), &paths);
            // One cache holds both: reading one never forgets the other's.
            assert!(files.iter().all(|f| cache.claude.consumed(f).is_some()));
            let shown: Vec<_> = rows
                .iter()
                .map(|u| (u.plan.as_deref(), u.label.as_deref(), u.five_hours.input))
                .collect();
            assert_eq!(shown, [(Some("claude_team"), Some("Acme Corp"), 300), (Some("claude_max"), Some("mail.example"), 40)]);
            assert_eq!(rows[0].config_dir, Some(work.dir.display().to_string()));
        }
        // And `claude`, which forgets what it did not read itself, still
        // counts the account it reads.
        assert_eq!(cache.claude(&mine, false, None, now(), &limits(&mine.dir), &no_sessions()).five_hours.input, 40);
    }

    #[test]
    fn one_accounts_limits_never_show_on_another() {
        let a = account("limits-a", "claude_max", "", "a@a.example", 1);
        let b = account("limits-b", "claude_max", "", "b@b.example", 1);
        let data = temp_dir("limits-data");
        let default = a.dir.clone();
        let path_a = limits_file(&data, &default, Some(&a.dir));
        let path_b = limits_file(&data, &default, Some(&b.dir));
        // The default account keeps the file from before accounts.
        assert_eq!(path_a, data.join("claude-limits.json"));
        assert_eq!(limits_file(&data, &default, None), path_a);
        assert_ne!(path_b, path_a);
        // A trailing separator is the same directory, the same file.
        let b_slash = PathBuf::from(format!("{}/", b.dir.display()));
        assert_eq!(limits_file(&data, &default, Some(&b_slash)), path_b);
        assert!(save_claude_limits(&path_a, STATUSLINE.as_bytes(), now() - HOUR_MS, None).unwrap());
        assert_eq!(claude_usage(&a, false, None, now(), &path_a, &no_sessions()).limits.len(), 2);
        let other = claude_usage(&b, false, None, now(), &path_b, &no_sessions());
        assert_eq!((other.limits.len(), other.as_of), (0, None));
    }

    #[test]
    fn a_claude_row_is_labelled_without_its_whole_email() {
        let dir = std::env::temp_dir().join(".claude-work");
        let label = |name, org, email| claude_label(name, org, email, &dir);
        let email = Some("me@acme.example");
        assert_eq!(label(Some(" Work "), Some("Acme"), email).as_deref(), Some("Work"));
        assert_eq!(label(None, Some("Acme"), email).as_deref(), Some("Acme"));
        assert_eq!(label(Some("  "), Some("me@acme.example's Organization"), email).as_deref(), Some("acme.example"));
        assert_eq!(label(None, Some(""), Some("no-at-sign")).as_deref(), Some(".claude-work"));
        assert_eq!(label(None, None, None).as_deref(), Some(".claude-work"));
    }

    #[test]
    fn each_config_dir_is_listed_once_default_then_configured_then_seen() {
        let root = std::env::temp_dir().join("mira-homes");
        let home = root.join("me");
        let work = root.join("work");
        let side = root.join("side");
        let configured = [
            crate::config::ClaudeAccount { name: "Work".into(), config_dir: work.display().to_string() },
            crate::config::ClaudeAccount { name: "Mine".into(), config_dir: home.join(".claude").display().to_string() },
        ];
        let seen = [side.clone(), PathBuf::from(format!("{}/", work.display())), home.join(".claude")];
        let homes = claude_homes(&home, None, &configured, &seen);
        let listed: Vec<_> = homes.iter().map(|h| (h.json.clone(), h.dir.clone(), h.name.as_deref())).collect();
        assert_eq!(
            listed,
            [
                // Without CLAUDE_CONFIG_DIR its .claude.json is the home's,
                // and the name configured for its directory is its own.
                (home.join(".claude.json"), home.join(".claude"), Some("Mine")),
                (work.join(".claude.json"), work.clone(), Some("Work")),
                (side.join(".claude.json"), side.clone(), None),
            ]
        );
        // With it, the default's .claude.json is inside that directory.
        let homes = claude_homes(&home, Some(&work), &[], std::slice::from_ref(&work));
        assert_eq!(homes, [ClaudeHome::new(&work.join(".claude.json"), &work)]);
    }

    #[test]
    fn an_agent_is_on_the_account_of_its_config_dir() {
        let work = account("agent-work", "claude_team", "Acme Corp", "me@acme.example", 1);
        let mine = account("agent-mine", "claude_max", "", "me@mail.example", 1);
        let transcript = work.dir.join("projects/-repo/s1.jsonl");
        let mut accounts = AgentAccounts::default();
        // No process to read here: the transcript decides, and an agent
        // with neither is on the default account, seen as nothing.
        let seen = accounts.seen(&[(None, Some(transcript.clone())), (None, None), (None, Some(transcript))]);
        assert_eq!(seen, std::slice::from_ref(&work.dir));
        let homes = claude_homes(&mine.dir, Some(&mine.dir), &[], &seen);
        assert_eq!(
            accounts.account(&homes, Some(&work.dir)),
            Some((work.dir.clone(), Some("Acme Corp".into())))
        );
        assert_eq!(accounts.account(&homes, None), Some((mine.dir.clone(), Some("mail.example".into()))));
        // A changed sign-in is read again.
        std::thread::sleep(std::time::Duration::from_millis(20));
        let json = serde_json::json!({ "oauthAccount": { "organizationName": "Acme Labs" } });
        write(&work.dir, ".claude.json", &json.to_string());
        assert_eq!(accounts.account(&homes, Some(&work.dir)).unwrap().1.as_deref(), Some("Acme Labs"));
        assert_eq!(accounts.account(&homes, Some(Path::new("/elsewhere"))), None);
    }

    #[test]
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn an_agent_process_s_own_config_dir_wins_and_is_read_once() {
        let dir = temp_dir("agent-env");
        let mut child = crate::proc_env::sleeping_child("CLAUDE_CONFIG_DIR", &dir);
        let pid = child.id();
        let mut accounts = AgentAccounts::default();
        let elsewhere = std::env::temp_dir().join("other/projects/-repo/s1.jsonl");
        let seen = accounts.seen(&[(Some(pid), Some(elsewhere))]);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(seen, std::slice::from_ref(&dir));
        // Gone now, and still known: its environment was read once.
        assert_eq!(accounts.config_dir(Some(pid), None), Some(dir));
        // Forgotten once it is no agent's.
        accounts.seen(&[]);
        assert!(accounts.env.is_empty());
    }

    #[test]
    fn a_claude_sign_in_is_a_subscription_with_its_plan() {
        let dir = temp_dir("claude-sub");
        let usage = claude_usage(&ClaudeHome::new(&write(&dir, ".claude.json", OAUTH), &dir), false, None, now(), &no_snapshot(), &no_sessions());
        assert_eq!(usage.login, Login::Subscription);
        assert_eq!(usage.plan.as_deref(), Some("claude_max"));
        assert_eq!(usage.email.as_deref(), Some("dev@example.com"));
        assert!(usage.limits.is_empty());
    }

    /// The sign-in, with Claude Code's answers about an environment key.
    fn oauth_with(approved: &str, rejected: &str) -> String {
        format!(
            r#"{{"oauthAccount":{{"organizationType":"claude_max"}},"customApiKeyResponses":{{"approved":[{approved}],"rejected":[{rejected}]}}}}"#
        )
    }

    #[test]
    fn an_approved_env_key_wins_over_a_claude_sign_in() {
        let dir = temp_dir("claude-key");
        let json = write(&dir, ".claude.json", &oauth_with(r#""abcdefghij0123456789""#, ""));
        let usage = claude_usage(&ClaudeHome::new(&json, &dir), true, None, now(), &no_snapshot(), &no_sessions());
        assert_eq!((usage.login, usage.plan, usage.note), (Login::ApiKey, None, None));
        // Without the key in the environment, the approval is moot.
        assert_eq!(claude_usage(&ClaudeHome::new(&json, &dir), false, None, now(), &no_snapshot(), &no_sessions()).login, Login::Subscription);
    }

    #[test]
    fn a_declined_env_key_leaves_the_plan_with_a_note() {
        let dir = temp_dir("claude-declined");
        let json = write(&dir, ".claude.json", &oauth_with("", r#""abcdefghij0123456789""#));
        let usage = claude_usage(&ClaudeHome::new(&json, &dir), true, None, now(), &no_snapshot(), &no_sessions());
        assert_eq!(usage.login, Login::Subscription);
        assert_eq!(usage.plan.as_deref(), Some("claude_max"));
        assert_eq!(usage.note.as_deref(), Some("API key in env, declined"));
        // No cost: the plan is what is billed.
        assert_eq!(usage.five_hours.cost, None);
        // Declined with no sign-in: nothing is billed at all.
        let alone = write(&dir, "alone.json", r#"{"customApiKeyResponses":{"approved":[],"rejected":["x"]}}"#);
        assert_eq!(claude_usage(&ClaudeHome::new(&alone, &dir), true, None, now(), &no_snapshot(), &no_sessions()).login, Login::None);
    }

    #[test]
    fn a_key_both_approved_and_rejected_is_plan_or_key() {
        let dir = temp_dir("claude-both");
        let json = write(&dir, ".claude.json", &oauth_with(r#""a""#, r#""b""#));
        let usage = claude_usage(&ClaudeHome::new(&json, &dir), true, None, now(), &no_snapshot(), &no_sessions());
        assert_eq!((usage.login, usage.plan.as_deref()), (Login::PlanOrApiKey, Some("claude_max")));
        assert_eq!(usage.five_hours.cost, None);
    }

    #[test]
    fn a_key_never_asked_about_is_taken_as_a_key() {
        let dir = temp_dir("claude-unasked");
        let json = write(&dir, ".claude.json", OAUTH);
        assert_eq!(claude_usage(&ClaudeHome::new(&json, &dir), true, None, now(), &no_snapshot(), &no_sessions()).login, Login::ApiKey);
        let empty = write(&dir, "empty.json", &oauth_with("", ""));
        assert_eq!(claude_usage(&ClaudeHome::new(&empty, &dir), true, None, now(), &no_snapshot(), &no_sessions()).login, Login::ApiKey);
    }

    #[test]
    fn a_key_helper_is_a_key_with_no_question_asked() {
        let dir = temp_dir("claude-helper");
        let json = write(&dir, ".claude.json", &oauth_with("", r#""b""#));
        write(&dir, "settings.json", r#"{"apiKeyHelper":"~/bin/key.sh"}"#);
        assert_eq!(claude_usage(&ClaudeHome::new(&json, &dir), false, None, now(), &no_snapshot(), &no_sessions()).login, Login::ApiKey);
        assert_eq!(claude_usage(&ClaudeHome::new(&json, &dir), true, None, now(), &no_snapshot(), &no_sessions()).login, Login::ApiKey);
    }

    #[test]
    fn claude_signed_out_or_missing_is_no_login() {
        let dir = temp_dir("claude-none");
        let out = claude_usage(&ClaudeHome::new(&write(&dir, ".claude.json", r#"{"hasCompletedOnboarding":true}"#), &dir), false, None, now(), &no_snapshot(), &no_sessions());
        assert_eq!((out.login, out.plan, out.email), (Login::None, None, None));
        assert_eq!(claude_usage(&ClaudeHome::new(&dir.join("missing.json"), &dir), false, None, now(), &no_snapshot(), &no_sessions()).login, Login::None);
        assert_eq!(claude_usage(&ClaudeHome::new(&write(&dir, "bad.json", "{not json"), &dir), false, None, now(), &no_snapshot(), &no_sessions()).login, Login::None);
    }

    #[test]
    fn codex_on_chatgpt_reads_its_limits_from_the_newest_rollout() {
        let dir = temp_dir("codex-sub");
        write(&dir, "auth.json", r#"{"auth_mode":"chatgpt","OPENAI_API_KEY":null,"tokens":{"id_token":"x"}}"#);
        let limits = |used: f64| {
            format!(
                r#"{{"type":"event_msg","payload":{{"type":"token_count","rate_limits":{{"primary":{{"used_percent":{used},"window_minutes":300,"resets_at":1795590902}},"secondary":null,"plan_type":"plus"}}}}}}"#
            )
        };
        let old = limits(99.0);
        write(&dir, "sessions/2026/10/31/rollout-2026-10-31T09-00-00-a.jsonl", &format!("{old}\n"));
        // A line that is not JSON is skipped.
        let rollout = [
            "x".repeat(1000),
            limits(10.0),
            limits(42.5),
            r#"{"type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":null}}"#.into(),
            "{half a line".into(),
        ]
        .join("\n");
        write(&dir, "sessions/2026/11/02/rollout-2026-11-02T09-00-00-b.jsonl", &rollout);
        let usage = codex_usage(&dir, &unset, None, now());
        assert_eq!(usage.login, Login::Subscription);
        assert_eq!(usage.plan.as_deref(), Some("plus"));
        // The sign-in Codex stored wins over a key in the environment.
        assert_eq!(codex_usage(&dir, &openai_key, None, now()).login, Login::Subscription);
        let five_hours = LimitWindow { used_percent: 42.5, window_minutes: 300, name: "5h".into(), resets_at: Some(1795590902), limit_reached: false };
        assert_eq!(usage.limits, vec![five_hours]);
    }

    #[test]
    fn an_account_is_in_use_when_signed_in_or_used() {
        let dir = temp_dir("in-use");
        let none = dir.join("missing.json");
        // Signed out, nothing used: a harness never used here.
        assert!(!claude_usage(&ClaudeHome::new(&none, &dir), false, None, now(), &no_snapshot(), &no_sessions()).in_use);
        // Signed in, nothing used yet.
        assert!(claude_usage(&ClaudeHome::new(&write(&dir, ".claude.json", OAUTH), &dir), false, None, now(), &no_snapshot(), &no_sessions()).in_use);
        // Signed out, but used lately: a key since removed.
        let line = reply("2026-11-02T11:00:00.000Z", "msg_a", "claude-opus-5-5", 10, 0);
        write_at(&dir, "projects/-repo/s1.jsonl", &format!("{line}\n"), now());
        assert!(claude_usage(&ClaudeHome::new(&none, &dir), false, None, now(), &no_snapshot(), &no_sessions()).in_use);
    }

    #[test]
    fn the_most_used_window_comes_first() {
        let dir = temp_dir("codex-worst");
        let line = r#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":12.0,"window_minutes":300},"secondary":{"used_percent":64.0,"window_minutes":10080}}}}"#;
        write(&dir, "sessions/2026/11/02/rollout-2026-11-02T09-00-00-a.jsonl", &format!("{line}\n"));
        let names: Vec<String> = codex_usage(&dir, &unset, None, now()).limits.into_iter().map(|w| w.name).collect();
        assert_eq!(names, ["weekly", "5h"]);
    }

    const STATUSLINE: &str = r#"{"model":{"id":"claude-opus-5-5"},"rate_limits":{
        "five_hour":{"used_percentage":23.5,"resets_at":1795590902},
        "seven_day":{"used_percentage":71,"resets_at":"2026-11-05T08:00:00.000Z"}}}"#;

    #[test]
    fn a_status_line_gives_both_windows() {
        let windows = statusline_windows(STATUSLINE.as_bytes());
        let seven_day_reset = parse_timestamp("2026-11-05T08:00:00.000Z").unwrap() / 1000;
        assert_eq!(
            windows,
            [
                LimitWindow { used_percent: 23.5, window_minutes: 300, name: "5h".into(), resets_at: Some(1795590902), limit_reached: false },
                LimitWindow { used_percent: 71.0, window_minutes: 10080, name: "weekly".into(), resets_at: Some(seven_day_reset), limit_reached: false },
            ]
        );
    }

    #[test]
    fn a_window_may_be_absent() {
        let only_week = r#"{"rate_limits":{"seven_day":{"used_percentage":12}}}"#;
        let windows = statusline_windows(only_week.as_bytes());
        assert_eq!(windows.len(), 1);
        assert_eq!((windows[0].window_minutes, windows[0].resets_at), (10080, None));
    }

    #[test]
    fn a_status_line_without_limits_keeps_the_snapshot() {
        let dir = temp_dir("statusline-keep");
        let path = dir.join("claude-limits.json");
        assert!(save_claude_limits(&path, STATUSLINE.as_bytes(), 1, None).unwrap());
        let saved = read_claude_limits(&path).unwrap();
        assert_eq!((saved.windows.len(), saved.saved_at), (2, 1));
        // An API-key session, or before the first response: no rate_limits.
        assert!(!save_claude_limits(&path, br#"{"model":{"id":"claude-opus-5-5"}}"#, 2, None).unwrap());
        // Not JSON at all.
        assert!(!save_claude_limits(&path, b"{not json", 3, None).unwrap());
        assert_eq!(read_claude_limits(&path), Some(saved));
        // Nothing left beside it.
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(names, ["claude-limits.json"]);
    }

    /// A refusal the way the fallback reads one: an assistant entry at
    /// `at`, its `apiErrorParams.rate_limit_info` rejected for `window`.
    fn refusal(at: &str, window: &str, resets_at: u64) -> String {
        serde_json::json!({
            "type": "assistant",
            "timestamp": at,
            "isApiErrorMessage": true,
            "apiErrorParams": { "rate_limit_info": { "status": "rejected", "rateLimitType": window, "resetsAt": resets_at } },
            "message": { "id": "err", "content": [] },
        })
        .to_string()
    }

    /// Signed in on a plan, with `snapshot` (status line JSON) saved at
    /// `saved_at` and `transcript` lines: Claude's account then.
    fn plan_with(name: &str, snapshot: Option<(&str, u64)>, transcript: &[String]) -> AccountUsage {
        let dir = temp_dir(name);
        let limits = dir.join("data/claude-limits.json");
        if let Some((json, saved_at)) = snapshot {
            assert!(save_claude_limits(&limits, json.as_bytes(), saved_at, None).unwrap());
        }
        if !transcript.is_empty() {
            write_at(&dir, "projects/-repo/s1.jsonl", &format!("{}\n", transcript.join("\n")), now());
        }
        claude_usage(&ClaudeHome::new(&write(&dir, ".claude.json", OAUTH), &dir), false, None, now(), &limits, &no_sessions())
    }

    const HOUR_MS: u64 = 3600 * 1000;

    #[test]
    fn the_status_lines_snapshot_gives_claudes_limits() {
        let usage = plan_with("limits-snapshot", Some((STATUSLINE, now() - HOUR_MS)), &[]);
        let shown: Vec<(&str, f64, bool)> = usage.limits.iter().map(|w| (w.name.as_str(), w.used_percent, w.limit_reached)).collect();
        assert_eq!(shown, [("weekly", 71.0, false), ("5h", 23.5, false)], "most used first");
        assert_eq!((usage.as_of, usage.limits_note, usage.limits_setup), (Some(now() - HOUR_MS), None, false));
    }

    #[test]
    fn a_window_that_has_reset_since_reads_empty() {
        let passed = format!(r#"{{"rate_limits":{{"five_hour":{{"used_percentage":88,"resets_at":{}}}}}}}"#, now() / 1000 - 60);
        let usage = plan_with("limits-reset", Some((&passed, now() - 2 * HOUR_MS)), &[]);
        assert_eq!((usage.limits[0].used_percent, usage.limits[0].resets_at), (0.0, Some(now() / 1000 - 60)));
    }

    #[test]
    fn an_api_key_has_no_plan_limits() {
        let dir = temp_dir("limits-key");
        let limits = dir.join("claude-limits.json");
        save_claude_limits(&limits, STATUSLINE.as_bytes(), now(), None).unwrap();
        write(&dir, "settings.json", r#"{"apiKeyHelper":"~/bin/key.sh"}"#);
        let usage = claude_usage(&ClaudeHome::new(&write(&dir, ".claude.json", OAUTH), &dir), false, None, now(), &limits, &no_sessions());
        assert_eq!(
            (usage.login, usage.limits.len(), usage.as_of, usage.limits_note, usage.limits_setup),
            (Login::ApiKey, 0, None, None, false)
        );
    }

    #[test]
    fn a_refused_request_shows_its_window_full() {
        let resets = now() / 1000 + 3600;
        let usage = plan_with("limits-refused", None, &[refusal("2026-11-02T11:00:00.000Z", "five_hour", resets)]);
        let w = &usage.limits[0];
        assert_eq!((w.window_minutes, w.used_percent, w.limit_reached, w.resets_at), (300, 100.0, true, Some(resets)));
        assert_eq!(usage.as_of, Some(now() - HOUR_MS));
        // One whose reset has passed says nothing any more.
        let stale = plan_with("limits-refused-old", None, &[refusal("2026-11-02T06:00:00.000Z", "five_hour", now() / 1000 - 1)]);
        assert!(stale.limits.is_empty());
    }

    #[test]
    fn the_newer_of_snapshot_and_refusal_wins() {
        let refused = [refusal("2026-11-02T11:00:00.000Z", "five_hour", now() / 1000 + 3600)];
        // The status line spoke after the refusal: its 5h stands.
        let newer = plan_with("limits-newer-snapshot", Some((STATUSLINE, now() - HOUR_MS / 2)), &refused);
        let five = newer.limits.iter().find(|w| w.window_minutes == 300).unwrap();
        assert_eq!((five.used_percent, five.limit_reached), (23.5, false));
        // The refusal came after: the 5h is full, the weekly still the snapshot's.
        let older = plan_with("limits-older-snapshot", Some((STATUSLINE, now() - 2 * HOUR_MS)), &refused);
        let shown: Vec<(u64, f64, bool)> = older.limits.iter().map(|w| (w.window_minutes, w.used_percent, w.limit_reached)).collect();
        assert_eq!(shown, [(300, 100.0, true), (10080, 71.0, false)]);
        assert_eq!(older.as_of, Some(now() - HOUR_MS));
    }

    #[test]
    fn each_window_keeps_its_own_refusal() {
        let soon = now() / 1000 + 3600;
        let week = now() / 1000 + 3 * 86400;
        // The weekly refused first, the 5h later, each still active.
        let both = [
            refusal("2026-11-02T08:00:00.000Z", "seven_day", week),
            refusal("2026-11-02T11:00:00.000Z", "five_hour", soon),
        ];
        let usage = plan_with("limits-two-refusals", None, &both);
        let mut shown: Vec<(u64, bool)> = usage.limits.iter().map(|w| (w.window_minutes, w.limit_reached)).collect();
        shown.sort();
        assert_eq!(shown, [(300, true), (10080, true)]);
        // The same across two files, the newer 5h one in the other file.
        let dir = temp_dir("limits-two-files");
        write_at(&dir, "projects/-repo/a.jsonl", &format!("{}\n", both[0]), now());
        write_at(&dir, "projects/-repo/b.jsonl", &format!("{}\n", both[1]), now());
        let across = claude_usage(&ClaudeHome::new(&write(&dir, ".claude.json", OAUTH), &dir), false, None, now(), &no_snapshot(), &no_sessions());
        assert_eq!(across.limits.iter().filter(|w| w.limit_reached).count(), 2);
        // A snapshot between the two beats only the older, weekly refusal.
        let between = plan_with("limits-between", Some((STATUSLINE, now() - 2 * HOUR_MS)), &both);
        let shown: Vec<(u64, f64, bool)> = between.limits.iter().map(|w| (w.window_minutes, w.used_percent, w.limit_reached)).collect();
        assert_eq!(shown, [(300, 100.0, true), (10080, 71.0, false)]);
    }

    #[test]
    fn a_plan_with_no_limits_says_how_to_get_them() {
        let none = plan_with("limits-note", None, &[]);
        assert_eq!(
            (none.limits_note.as_deref(), none.limits_setup),
            (Some("Your plan's limits come from Claude Code's status line, which mira hooks setup wraps."), true)
        );
        // The user's own status line is not ours: setup would wrap it.
        let dir = temp_dir("limits-note-theirs");
        write(&dir, "settings.json", r#"{"statusLine":{"type":"command","command":"~/bin/my-status"}}"#);
        assert!(claude_usage(&ClaudeHome::new(&write(&dir, ".claude.json", OAUTH), &dir), false, None, now(), &no_snapshot(), &no_sessions()).limits_setup);
        let dir = temp_dir("limits-note-ours");
        let ours = format!("\"{}\" claude-statusline", dir.join("mira").display());
        let ours = serde_json::json!({ "statusLine": { "type": "command", "command": ours } });
        write(&dir, "settings.json", &ours.to_string());
        let usage = claude_usage(&ClaudeHome::new(&write(&dir, ".claude.json", OAUTH), &dir), false, None, now(), &no_snapshot(), &no_sessions());
        assert_eq!(
            (usage.limits_note.as_deref(), usage.limits_setup),
            (Some("Limits appear after Claude Code's next reply."), false)
        );
    }

    #[test]
    fn codex_limits_are_as_of_their_rollout_line() {
        let dir = temp_dir("codex-as-of");
        let line = r#"{"timestamp":"2026-11-02T11:00:00.000Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":5,"window_minutes":300}}}}"#;
        write(&dir, "sessions/2026/11/02/rollout-2026-11-02T09-00-00-a.jsonl", &format!("{line}\n"));
        assert_eq!(codex_usage(&dir, &unset, None, now()).as_of, Some(now() - HOUR_MS));
    }

    /// A `token_count` line at `at` for the bucket `id`, its primary
    /// window `primary` (a JSON value, possibly null), on `plan`.
    fn bucket_line(at: &str, id: &str, primary: &str, plan: &str) -> String {
        format!(
            r#"{{"timestamp":"{at}","type":"event_msg","payload":{{"type":"token_count","info":null,"rate_limits":{{"limit_id":"{id}","primary":{primary},"secondary":null,"plan_type":"{plan}"}}}}}}"#
        )
    }

    const THIRTY_DAYS_98: &str = r#"{"used_percent":98.0,"window_minutes":43200,"resets_at":1795590902}"#;

    #[test]
    fn a_bucket_with_no_window_hides_no_other() {
        let dir = temp_dir("codex-buckets");
        // As Codex writes them now: the codex bucket, then a premium one
        // with both windows null, which names another plan.
        let lines = [
            bucket_line("2026-11-02T11:00:00.000Z", "codex", THIRTY_DAYS_98, "go"),
            bucket_line("2026-11-02T11:00:01.000Z", "premium", "null", "plus"),
        ];
        write(&dir, "sessions/2026/11/02/rollout-2026-11-02T09-00-00-a.jsonl", &format!("{}\n", lines.join("\n")));
        let usage = codex_usage(&dir, &unset, None, now());
        let shown: Vec<(&str, f64)> = usage.limits.iter().map(|w| (w.name.as_str(), w.used_percent)).collect();
        assert_eq!(shown, [("30 days", 98.0)]);
        assert_eq!((usage.as_of, usage.plan.as_deref()), (Some(now() - HOUR_MS), Some("go")));
    }

    #[test]
    fn two_buckets_with_the_same_window_are_both_shown_named() {
        let dir = temp_dir("codex-two-buckets");
        let premium = r#"{"used_percent":40.0,"window_minutes":43200}"#;
        let lines = [
            bucket_line("2026-11-02T11:00:00.000Z", "codex", THIRTY_DAYS_98, "go"),
            bucket_line("2026-11-02T11:00:01.000Z", "premium", premium, "go"),
        ];
        write(&dir, "sessions/2026/11/02/rollout-2026-11-02T09-00-00-a.jsonl", &format!("{}\n", lines.join("\n")));
        let shown: Vec<(String, f64)> = codex_usage(&dir, &unset, None, now()).limits.into_iter().map(|w| (w.name, w.used_percent)).collect();
        assert_eq!(shown, [("30 days".to_string(), 98.0), ("premium 30 days".to_string(), 40.0)]);
    }

    #[test]
    fn a_codex_window_that_has_reset_since_reads_empty() {
        let dir = temp_dir("codex-reset");
        let reset = now() / 1000 - 60;
        let full = format!(r#"{{"used_percent":100.0,"window_minutes":43200,"resets_at":{reset}}}"#);
        let line = bucket_line("2026-10-28T10:00:00.000Z", "codex", &full, "go");
        write(&dir, "sessions/2026/10/28/rollout-2026-10-28T09-00-00-a.jsonl", &format!("{line}\n"));
        let limits = codex_usage(&dir, &unset, None, now()).limits;
        assert_eq!((limits[0].used_percent, limits[0].resets_at), (0.0, Some(reset)));
    }

    #[test]
    fn a_rollout_with_no_limits_yet_leaves_the_previous_ones() {
        let dir = temp_dir("codex-fallback");
        let earlier = bucket_line("2026-11-02T10:00:00.000Z", "codex", THIRTY_DAYS_98, "go");
        write(&dir, "sessions/2026/11/02/rollout-2026-11-02T09-00-00-a.jsonl", &format!("{earlier}\n"));
        // A session on its first turn: tokens, no limits yet.
        let first_turn = r#"{"timestamp":"2026-11-02T11:30:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":10,"output_tokens":1}},"rate_limits":null}}"#;
        write(&dir, "sessions/2026/11/02/rollout-2026-11-02T11-29-00-b.jsonl", &format!("{first_turn}\n"));
        let usage = codex_usage(&dir, &unset, None, now());
        assert_eq!(usage.limits.iter().map(|w| w.used_percent).collect::<Vec<_>>(), [98.0]);
        assert_eq!(usage.as_of, Some(now() - 2 * HOUR_MS));
        assert_eq!(usage.five_hours.input, 10, "the new rollout still counts its tokens");
    }

    #[test]
    fn a_clock_reads_hours_and_minutes() {
        let clock = local_clock(now());
        let hm = clock.trim_end_matches(" UTC");
        assert!(hm.len() == 5 && hm.as_bytes()[2] == b':' && hm.replace(':', "").bytes().all(|b| b.is_ascii_digit()), "{clock}");
    }

    #[test]
    fn a_window_is_named_by_its_length() {
        assert_eq!([300, 10080, 43200, 60].map(window_name), ["5h", "weekly", "30 days", "60m"]);
    }

    #[test]
    fn codex_on_a_key_is_an_api_key() {
        let dir = temp_dir("codex-key");
        write(&dir, "auth.json", r#"{"auth_mode":"apikey"}"#);
        assert_eq!(codex_usage(&dir, &unset, None, now()).login, Login::ApiKey);
        // A stored key is a key whatever the mode says.
        write(&dir, "auth.json", r#"{"OPENAI_API_KEY":"sk-test"}"#);
        let usage = codex_usage(&dir, &unset, None, now());
        assert_eq!((usage.login, usage.limits), (Login::ApiKey, vec![]));
    }

    #[test]
    fn codex_uses_a_key_from_the_environment_only_with_no_login_stored() {
        let dir = temp_dir("codex-env");
        assert_eq!(codex_usage(&dir, &openai_key, None, now()).login, Login::ApiKey);
        write(&dir, "auth.json", r#"{"auth_mode":null,"OPENAI_API_KEY":null,"tokens":null}"#);
        assert_eq!(codex_usage(&dir, &openai_key, None, now()).login, Login::ApiKey);
        // An older Codex's sign-in: tokens, no mode.
        write(&dir, "auth.json", r#"{"tokens":{"id_token":"x"}}"#);
        assert_eq!(codex_usage(&dir, &openai_key, None, now()).login, Login::Subscription);
    }

    const AZURE: &str = r#"model = "gpt-6"
model_provider = "azure"

[model_providers.azure]
name = "Azure OpenAI"
base_url = "http://llm.example:4000/v1"
env_key = "AZURE_KEY"
"#;

    #[test]
    fn codex_on_a_custom_provider_is_on_its_key() {
        let dir = temp_dir("codex-provider");
        write(&dir, "config.toml", AZURE);
        // Codex sends to the provider, not to OpenAI: a sign-in stored for
        // OpenAI is not what it uses.
        write(&dir, "auth.json", r#"{"auth_mode":"chatgpt"}"#);
        let usage = codex_usage(&dir, &|name| name == "AZURE_KEY", Some("https://ignored.example/v1"), now());
        assert_eq!(
            (usage.login, usage.note, usage.provider.as_deref()),
            (Login::ApiKey, None, Some("Azure OpenAI · llm.example:4000"))
        );
    }

    const OPENAI_PROXY: &str = r#"model_provider = "proxy"

[model_providers.proxy]
name = "Team Proxy"
base_url = "https://proxy.example/v1"
requires_openai_auth = true
"#;

    #[test]
    fn a_provider_on_openai_auth_takes_codexs_own_login() {
        let dir = temp_dir("codex-openai-proxy");
        write(&dir, "config.toml", OPENAI_PROXY);
        write(&dir, "auth.json", r#"{"auth_mode":"chatgpt"}"#);
        let usage = codex_usage(&dir, &unset, None, now());
        assert_eq!(
            (usage.login, usage.note, usage.provider.as_deref()),
            (Login::Subscription, None, Some("Team Proxy · proxy.example"))
        );
        std::fs::remove_file(dir.join("auth.json")).unwrap();
        let usage = codex_usage(&dir, &openai_key, None, now());
        assert_eq!((usage.login, usage.note), (Login::ApiKey, None));
    }

    /// A rollout's first line, saying which provider it ran on.
    fn session_meta(provider: &str) -> String {
        format!(r#"{{"timestamp":"2026-11-02T09:00:00.000Z","type":"session_meta","payload":{{"model_provider":"{provider}"}}}}"#)
    }

    /// A turn's tokens, with no limits.
    fn tokens_line(at: &str, input: u64) -> String {
        format!(
            r#"{{"timestamp":"{at}","type":"event_msg","payload":{{"type":"token_count","info":{{"last_token_usage":{{"input_tokens":{input},"output_tokens":1}}}},"rate_limits":null}}}}"#
        )
    }

    #[test]
    fn a_custom_provider_shows_none_of_the_limits_from_before_the_switch() {
        let dir = temp_dir("codex-provider-switch");
        write(&dir, "config.toml", AZURE);
        let key = |name: &str| name == "AZURE_KEY";
        // On OpenAI, with its limits and plan; then on the gateway, which
        // sends none.
        let on_openai = [
            session_meta("openai"),
            tokens_line("2026-11-02T10:00:00.000Z", 100),
            bucket_line("2026-11-02T10:00:00.000Z", "codex", THIRTY_DAYS_98, "plus"),
        ]
        .join("\n");
        write(&dir, "sessions/2026/11/02/rollout-2026-11-02T09-00-00-a.jsonl", &format!("{on_openai}\n"));
        let on_azure = [session_meta("azure"), tokens_line("2026-11-02T11:00:00.000Z", 10)].join("\n");
        write(&dir, "sessions/2026/11/02/rollout-2026-11-02T10-30-00-b.jsonl", &format!("{on_azure}\n"));
        let usage = codex_usage(&dir, &key, None, now());
        assert_eq!(
            (usage.login, usage.provider.as_deref(), usage.plan, usage.limits, usage.as_of),
            (Login::ApiKey, Some("Azure OpenAI · llm.example:4000"), None, vec![], None)
        );
        assert_eq!(usage.five_hours.input, 110, "tokens were used on both");

        // A rollout on the gateway that does carry limits counts.
        let with_limits = [session_meta("azure"), bucket_line("2026-11-02T11:30:00.000Z", "codex", THIRTY_DAYS_98, "pro")].join("\n");
        write(&dir, "sessions/2026/11/02/rollout-2026-11-02T11-00-00-c.jsonl", &format!("{with_limits}\n"));
        let usage = codex_usage(&dir, &key, None, now());
        assert_eq!((usage.plan.as_deref(), usage.limits.len()), (Some("pro"), 1));
    }

    #[test]
    fn codex_on_a_custom_provider_without_its_key_says_which_is_missing() {
        let dir = temp_dir("codex-provider-unset");
        write(&dir, "config.toml", AZURE);
        let usage = codex_usage(&dir, &openai_key, None, now());
        assert_eq!(
            (usage.login, usage.note.as_deref(), usage.provider.as_deref()),
            (Login::None, Some("AZURE_KEY not set"), Some("Azure OpenAI · llm.example:4000"))
        );
    }

    #[test]
    fn codex_on_openai_names_only_a_base_url_it_is_given() {
        let dir = temp_dir("codex-base-url");
        write(&dir, "config.toml", "model_provider = \"openai\"\n");
        write(&dir, "auth.json", r#"{"auth_mode":"chatgpt"}"#);
        let usage = codex_usage(&dir, &unset, Some("https://user:secret@proxy.example:8443/v1"), now());
        assert_eq!((usage.login, usage.provider.as_deref()), (Login::Subscription, Some("proxy.example:8443")));
        assert_eq!(codex_usage(&dir, &unset, None, now()).provider, None);
    }

    #[test]
    fn claude_names_the_host_of_its_base_url() {
        let dir = temp_dir("claude-base-url");
        let json = write(&dir, ".claude.json", OAUTH);
        let usage = claude_usage(&ClaudeHome::new(&json, &dir), false, Some("https://gateway.example/anthropic"), now(), &no_snapshot(), &no_sessions());
        assert_eq!((usage.login, usage.provider.as_deref()), (Login::Subscription, Some("gateway.example")));
        assert_eq!(claude_usage(&ClaudeHome::new(&json, &dir), false, None, now(), &no_snapshot(), &no_sessions()).provider, None);
    }

    #[test]
    fn codex_with_nothing_on_disk_is_no_login() {
        let dir = temp_dir("codex-none");
        let usage = codex_usage(&dir.join("missing"), &unset, None, now());
        assert_eq!((usage.login, usage.plan, usage.limits), (Login::None, None, vec![]));
    }

    #[test]
    fn a_claude_account_is_its_user_and_organization() {
        let dir = temp_dir("account-id");
        let by_id = write(&dir, "ids.json", r#"{"oauthAccount":{"accountUuid":"u-1","organizationUuid":"o-1","emailAddress":"me@a.example"}}"#);
        assert_eq!(claude_account_id(&by_id).as_deref(), Some("u-1/o-1"));
        let by_name = write(&dir, "names.json", r#"{"oauthAccount":{"emailAddress":"me@a.example","organizationName":"Acme"}}"#);
        assert_eq!(claude_account_id(&by_name).as_deref(), Some("me@a.example/Acme"));
        let out = write(&dir, "out.json", r#"{"hasCompletedOnboarding":true}"#);
        assert_eq!(claude_account_id(&out), None);
        assert_eq!(claude_account_id(&dir.join("missing.json")), None);
    }

    const LOGIN_LINE: &str = r#"{"type":"system","subtype":"local_command","content":"<command-name>/login</command-name>\n<command-message>login</command-message>\n<command-args></command-args>","timestamp":"2026-11-02T12:00:00.000Z"}"#;

    fn append(path: &Path, line: &str) {
        use std::io::Write;
        let mut file = std::fs::File::options().append(true).create(true).open(path).unwrap();
        writeln!(file, "{line}").unwrap();
    }

    #[test]
    fn a_session_first_seen_is_on_the_current_account() {
        let dir = temp_dir("session-first");
        assert_eq!(session_account(&dir, "s1", "old", None, now()).unwrap(), "old");
        assert_eq!(read_session(&dir, "s1").unwrap().account_at(now()), Some("old"));
    }

    #[test]
    fn a_running_session_stays_on_its_account_when_another_signs_in() {
        let dir = temp_dir("session-stays");
        let transcript = write(&dir, "s1.jsonl", &format!("{}\n", reply("2026-11-02T11:00:00.000Z", "m1", "claude-opus-5-5", 1, 1)));
        assert_eq!(session_account(&dir, "s1", "old", Some(&transcript), now()).unwrap(), "old");
        // Another session ran /login; .claude.json names the new account.
        append(&transcript, &reply("2026-11-02T11:30:00.000Z", "m2", "claude-opus-5-5", 1, 1));
        assert_eq!(session_account(&dir, "s1", "new", Some(&transcript), now() + 1).unwrap(), "old");
        assert_eq!(session_account(&dir, "s1", "new", Some(&transcript), now() + 2).unwrap(), "old");
    }

    #[test]
    fn a_session_that_signs_in_moves_to_the_new_account() {
        let dir = temp_dir("session-moves");
        let transcript = write(&dir, "s1.jsonl", "");
        assert_eq!(session_account(&dir, "s1", "old", Some(&transcript), now()).unwrap(), "old");
        append(&transcript, LOGIN_LINE);
        assert_eq!(session_account(&dir, "s1", "new", Some(&transcript), now() + 10).unwrap(), "new");
        let record = read_session(&dir, "s1").unwrap();
        assert_eq!((record.account_at(now() + 5), record.account_at(now() + 10)), (Some("old"), Some("new")));
    }

    #[test]
    fn a_login_already_read_does_not_move_the_session_again() {
        let dir = temp_dir("session-read");
        let transcript = write(&dir, "s1.jsonl", &format!("{LOGIN_LINE}\n"));
        // Tied after the /login: the line is behind what was read.
        tie_session(&dir, "s1", "second", now(), std::fs::metadata(&transcript).unwrap().len()).unwrap();
        assert_eq!(session_account(&dir, "s1", "third", Some(&transcript), now() + 1).unwrap(), "second");
        // First seen on a transcript that already holds one: the same.
        let other = write(&dir, "s2.jsonl", &format!("{LOGIN_LINE}\n"));
        session_account(&dir, "s2", "second", Some(&other), now()).unwrap();
        assert_eq!(session_account(&dir, "s2", "third", Some(&other), now() + 1).unwrap(), "second");
    }

    #[test]
    fn a_resume_on_the_same_account_adds_no_tie() {
        let dir = temp_dir("session-resume");
        tie_session(&dir, "s1", "old", now(), 0).unwrap();
        tie_session(&dir, "s1", "old", now() + 1, 100).unwrap();
        assert_eq!(read_session(&dir, "s1").unwrap().ties.len(), 1);
        // A resume after the account changed runs on the new one.
        tie_session(&dir, "s1", "new", now() + 2, 200).unwrap();
        assert_eq!(session_account(&dir, "s1", "new", None, now() + 3).unwrap(), "new");
    }

    #[test]
    fn a_session_id_that_is_not_a_file_name_is_refused() {
        let dir = temp_dir("session-id");
        for id in ["../s1", "a/b", "a\\b", "..", "", "c:d", "s1.old"] {
            assert!(session_account(&dir, id, "old", None, now()).is_err(), "{id:?}");
            assert!(tie_session(&dir, id, "old", now(), 0).is_err(), "{id:?}");
        }
        assert!(!dir.with_file_name("s1.json").exists());
    }

    #[test]
    fn a_session_not_drawn_for_a_week_is_forgotten_when_another_starts() {
        let dir = temp_dir("session-prune");
        tie_session(&dir, "s1", "old", now(), 0).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_millis(8 * DAY_MS);
        std::fs::File::options().write(true).open(dir.join("s1.json")).unwrap().set_modified(old).unwrap();
        let wall = std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
        tie_session(&dir, "s2", "old", wall, 0).unwrap();
        assert_eq!(read_session(&dir, "s1"), None);
        assert!(read_session(&dir, "s2").is_some());
    }

    #[test]
    fn each_config_dir_keeps_its_own_sessions() {
        let data = temp_dir("session-dirs");
        let default = data.join("home/.claude");
        let a = sessions_dir(&data, &default, None);
        assert_eq!(sessions_dir(&data, &default, Some(&default)), a);
        assert_ne!(sessions_dir(&data, &default, Some(&data.join("work"))), a);
    }

    #[test]
    fn a_login_on_the_same_account_is_not_taken_for_a_later_switch() {
        let dir = temp_dir("session-same-login");
        let transcript = write(&dir, "s1.jsonl", "");
        session_account(&dir, "s1", "old", Some(&transcript), now()).unwrap();
        // Signed in again to the same account, or the login cancelled.
        append(&transcript, LOGIN_LINE);
        assert_eq!(session_account(&dir, "s1", "old", Some(&transcript), now() + 1).unwrap(), "old");
        // Then another session signs in elsewhere.
        assert_eq!(session_account(&dir, "s1", "new", Some(&transcript), now() + 2).unwrap(), "old");
    }

    #[test]
    fn a_login_line_half_written_is_read_once_whole() {
        let dir = temp_dir("session-half-line");
        let transcript = write(&dir, "s1.jsonl", "");
        session_account(&dir, "s1", "old", Some(&transcript), now()).unwrap();
        std::fs::write(&transcript, LOGIN_LINE).unwrap();
        assert_eq!(session_account(&dir, "s1", "new", Some(&transcript), now() + 1).unwrap(), "old");
        append(&transcript, "");
        assert_eq!(session_account(&dir, "s1", "new", Some(&transcript), now() + 2).unwrap(), "new");
    }

    #[test]
    fn a_rewritten_transcript_is_read_from_its_start() {
        let dir = temp_dir("session-rewritten");
        tie_session(&dir, "s1", "old", now(), 100_000).unwrap();
        let transcript = write(&dir, "s1.jsonl", &format!("{LOGIN_LINE}\n"));
        assert_eq!(session_account(&dir, "s1", "new", Some(&transcript), now() + 1).unwrap(), "new");
    }

    fn signed_in_as(user: &str) -> String {
        format!(r#"{{"oauthAccount":{{"accountUuid":"{user}","organizationUuid":"org","organizationType":"claude_max","emailAddress":"{user}@a.example"}}}}"#)
    }

    /// A status line drawn by `session`, its five hours `used` per cent.
    fn drawn_by(dir: &Path, session: &str, used: u32) -> String {
        let transcript = dir.join(format!("projects/-repo/{session}.jsonl"));
        serde_json::json!({
            "session_id": session,
            "transcript_path": transcript,
            "rate_limits": { "five_hour": { "used_percentage": used, "resets_at": 1795590902 } },
        })
        .to_string()
    }

    fn five_hours_shown(dir: &Path, json: &Path, snapshot: &Path) -> Vec<f64> {
        claude_usage(&ClaudeHome::new(json, dir), false, None, now(), snapshot, &no_sessions()).limits.iter().map(|w| w.used_percent).collect()
    }

    #[test]
    fn only_a_session_on_the_account_signed_in_now_writes_its_limits() {
        let dir = temp_dir("statusline-accounts");
        let (snapshot, sessions) = (dir.join("data/claude-limits.json"), dir.join("data/sessions"));
        let json = write(&dir, ".claude.json", &signed_in_as("a"));
        write(&dir, "projects/-repo/s-old.jsonl", "");
        let draw = |session: &str, used: u32, at: u64| {
            save_statusline_limits(&snapshot, &json, &sessions, drawn_by(&dir, session, used).as_bytes(), at).unwrap()
        };
        assert!(draw("s-old", 10, now()));
        assert_eq!(read_claude_limits(&snapshot).unwrap().account.as_deref(), Some("a/org"));
        // Another session signs in to B; s-old still runs on A.
        write(&dir, ".claude.json", &signed_in_as("b"));
        assert!(!draw("s-old", 90, now() + 1));
        assert!(draw("s-new", 30, now() + 2));
        assert!(!draw("s-old", 95, now() + 3), "a late redraw on A is ignored");
        let saved = read_claude_limits(&snapshot).unwrap();
        assert_eq!((saved.account.as_deref(), saved.saved_at), (Some("b/org"), now() + 2));
        assert_eq!(five_hours_shown(&dir, &json, &snapshot), [30.0]);
    }

    #[test]
    fn another_accounts_snapshot_is_not_shown() {
        let dir = temp_dir("statusline-reader");
        let snapshot = dir.join("data/claude-limits.json");
        let json = write(&dir, ".claude.json", &signed_in_as("a"));
        save_claude_limits(&snapshot, drawn_by(&dir, "s1", 10).as_bytes(), now(), Some("a/org")).unwrap();
        assert_eq!(five_hours_shown(&dir, &json, &snapshot), [10.0]);
        write(&dir, ".claude.json", &signed_in_as("b"));
        let usage = claude_usage(&ClaudeHome::new(&json, &dir), false, None, now(), &snapshot, &no_sessions());
        assert!(usage.limits.is_empty());
        assert!(usage.limits_note.is_some());
        // One from before accounts were kept is shown until replaced.
        save_claude_limits(&snapshot, drawn_by(&dir, "s1", 20).as_bytes(), now(), None).unwrap();
        assert_eq!(five_hours_shown(&dir, &json, &snapshot), [20.0]);
    }

    #[test]
    fn a_status_line_with_no_session_or_no_plan_writes_as_before() {
        let dir = temp_dir("statusline-plain");
        let (snapshot, sessions) = (dir.join("data/claude-limits.json"), dir.join("data/sessions"));
        let json = write(&dir, ".claude.json", &signed_in_as("a"));
        assert!(save_statusline_limits(&snapshot, &json, &sessions, STATUSLINE.as_bytes(), now()).unwrap());
        assert_eq!(read_claude_limits(&snapshot).unwrap().account.as_deref(), Some("a/org"));
        let key = write(&dir, "key.json", r#"{"hasCompletedOnboarding":true}"#);
        let input = drawn_by(&dir, "s1", 10);
        assert!(save_statusline_limits(&snapshot, &key, &sessions, input.as_bytes(), now()).unwrap());
        assert_eq!(read_claude_limits(&snapshot).unwrap().account, None);
    }

    fn session_start(dir: &Path, session: &str, source: &str) -> String {
        let transcript = dir.join(format!("projects/-repo/{session}.jsonl"));
        serde_json::json!({ "session_id": session, "source": source, "transcript_path": transcript }).to_string()
    }

    #[test]
    fn a_session_resumed_after_a_login_elsewhere_is_on_the_new_account() {
        let dir = temp_dir("session-start");
        let (snapshot, sessions) = (dir.join("data/claude-limits.json"), dir.join("data/sessions"));
        let json = write(&dir, ".claude.json", &signed_in_as("a"));
        write(&dir, "projects/-repo/s1.jsonl", "");
        let start = |source: &str, at: u64| tie_started_session(&json, &sessions, session_start(&dir, "s1", source).as_bytes(), at).unwrap();
        let draw = |used: u32, at: u64| {
            save_statusline_limits(&snapshot, &json, &sessions, drawn_by(&dir, "s1", used).as_bytes(), at).unwrap()
        };
        assert!(start("startup", now()));
        assert_eq!(read_session(&sessions, "s1").unwrap().account_at(now()), Some("a/org"));
        write(&dir, ".claude.json", &signed_in_as("b"));
        // The same process goes on, on A.
        assert!(!start("compact", now() + 1));
        assert!(!start("clear", now() + 2));
        assert!(!draw(40, now() + 3));
        // A new process on the same session reads B.
        assert!(start("resume", now() + 4));
        assert!(draw(50, now() + 5));
        assert_eq!(read_claude_limits(&snapshot).unwrap().account.as_deref(), Some("b/org"));
    }

    #[test]
    fn a_start_with_no_plan_signed_in_ties_nothing() {
        let dir = temp_dir("session-start-key");
        let sessions = dir.join("sessions");
        let json = write(&dir, ".claude.json", r#"{"hasCompletedOnboarding":true}"#);
        assert!(!tie_started_session(&json, &sessions, session_start(&dir, "s1", "startup").as_bytes(), now()).unwrap());
        assert_eq!(read_session(&sessions, "s1"), None);
    }

    /// The config directory of `name`, signed in to B, with `transcripts`
    /// (path under `projects/-repo`, lines) and `ties` (session, account,
    /// from when): B's usage, read once.
    fn after_a_switch(name: &str, transcripts: &[(&str, Vec<String>)], ties: &[(&str, &str, &str)]) -> AccountUsage {
        let dir = temp_dir(name);
        let sessions = dir.join("data/sessions");
        let json = write(&dir, ".claude.json", &signed_in_as("b"));
        for (path, lines) in transcripts {
            write_at(&dir, &format!("projects/-repo/{path}"), &format!("{}\n", lines.join("\n")), now());
        }
        for (session, account, at) in ties {
            tie_session(&sessions, session, account, parse_timestamp(at).unwrap(), 0).unwrap();
        }
        claude_usage(&ClaudeHome::new(&json, &dir), false, None, now(), &no_snapshot(), &sessions)
    }

    fn opus(at: &str, id: &str, input: u64) -> Vec<String> {
        vec![reply(at, id, "claude-opus-5-5", input, 0)]
    }

    #[test]
    fn only_what_the_account_signed_in_now_used_is_counted() {
        let usage = after_a_switch(
            "count-by-account",
            &[
                ("s-old.jsonl", opus("2026-11-02T11:00:00.000Z", "m1", 100)),
                ("s-new.jsonl", opus("2026-11-02T11:30:00.000Z", "m2", 7)),
                // From before records were kept: counted, as it was.
                ("s-before.jsonl", opus("2026-11-02T10:00:00.000Z", "m3", 5)),
                // A subagent is on its session's account.
                ("s-old/subagents/agent-1.jsonl", opus("2026-11-02T11:05:00.000Z", "m4", 50)),
                ("s-new/subagents/agent-2.jsonl", opus("2026-11-02T11:35:00.000Z", "m5", 3)),
            ],
            &[("s-old", "a/org", "2026-11-02T09:00:00.000Z"), ("s-new", "b/org", "2026-11-02T11:20:00.000Z")],
        );
        assert_eq!(usage.five_hours.input, 7 + 5 + 3);
    }

    #[test]
    fn a_session_that_signed_in_counts_from_then() {
        let mut lines = opus("2026-11-02T11:00:00.000Z", "m1", 100);
        lines.extend(opus("2026-11-02T11:30:00.000Z", "m2", 7));
        let usage = after_a_switch(
            "count-from-login",
            &[("s1.jsonl", lines)],
            &[("s1", "a/org", "2026-11-02T09:00:00.000Z"), ("s1", "b/org", "2026-11-02T11:15:00.000Z")],
        );
        assert_eq!(usage.five_hours.input, 7);
    }

    #[test]
    fn the_old_accounts_refusal_does_not_fill_the_new_ones_window() {
        let resets = now() / 1000 + 3600;
        let refused = vec![refusal("2026-11-02T11:00:00.000Z", "five_hour", resets)];
        let usage = after_a_switch("refused-by-account", &[("s-old.jsonl", refused.clone())], &[("s-old", "a/org", "2026-11-02T09:00:00.000Z")]);
        assert!(usage.limits.iter().all(|w| !w.limit_reached), "{:?}", usage.limits);
        // The same refusal on B's own session is B's.
        let usage = after_a_switch("refused-by-account-own", &[("s-new.jsonl", refused)], &[("s-new", "b/org", "2026-11-02T09:00:00.000Z")]);
        assert!(usage.limits.iter().any(|w| w.limit_reached));
    }
}
