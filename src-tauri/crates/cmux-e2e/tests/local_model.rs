//! The real Pi, OpenCode, Claude Code and Codex, on a local model: Qwen 3.5 0.8B
//! under `llama-server`, so they cost nothing and need no login. The debug
//! app, as the ordinary e2e tests run; only the harnesses a test uses are
//! the real ones in the sandbox's PATH, with a `node` new enough for Pi.
//!
//! Skipped unless `MIRA_E2E=1` and `MIRA_E2E_LOCAL=1`, and when
//! `llama-server`, the model, or a harness the test uses is missing (`pi`
//! and its `node`, `opencode`, `claude`, `codex`). The model is `MIRA_E2E_MODEL`, by
//! default `~/models/Qwen3.5-0.8B-Q8_0.gguf`.
//!
//! OpenCode runs only as a role here. A plain OpenCode talks to the per-user
//! background service, on a fixed port that the person's own OpenCode
//! already holds; a role's runs `--standalone`, on a server of its own.
//!
//! Only what a 0.8B model does reliably is asked of it: to say a word it
//! was given. Replies are read from each harness's own store, never the
//! screen: Pi's, Claude Code's and Codex's session files, and OpenCode's
//! sessions as `opencode session export` gives them.

// The sandbox symlinks the person's node, fd and rg into its HOME, and the
// suite runs on macOS only: none of this builds on Windows.
#![cfg(unix)]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use cmux_e2e::{on_path, Sandbox};
use cmux_protocol::Request;
use serde_json::Value;

/// A small model at work, thinking aloud first.
const REPLY: Duration = Duration::from_secs(240);
const LONG: Duration = Duration::from_secs(45);
/// A fresh Codex's first turn of filler on the CI runner, which reads a
/// prompt at about 70 tokens a second: Codex's system prompt and the
/// filler come to some 12k tokens, none of them cached yet.
const LONG_TURN: Duration = Duration::from_secs(480);

/// The model the tests run, from `MIRA_E2E_MODEL`.
fn model() -> PathBuf {
    std::env::var_os("MIRA_E2E_MODEL").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("models/Qwen3.5-0.8B-Q8_0.gguf")
    })
}

/// The first `node` on the PATH that Pi runs on: 22.19 or later (its
/// `engines`). Pi's launcher prefers a Node its installer put in the home
/// (`~/.local/share/pi-node`), which a sandbox's home does not have, and
/// otherwise takes the first on the pane's PATH — where macOS's
/// `path_helper` puts `/usr/local/bin` first, and with it whatever old
/// `node` is there.
fn node() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join("node")).filter(|n| n.is_file()).find(|n| {
        let out = Command::new(n).arg("--version").output().ok();
        let version = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_start_matches('v').to_string());
        let parts: Vec<u32> = version.unwrap_or_default().split('.').filter_map(|p| p.parse().ok()).collect();
        matches!(parts[..], [major, minor, ..] if (major, minor) >= (22, 19))
    })
}

/// Why a test of the harnesses `tools` cannot run here, if it cannot.
fn missing(tools: &[&str]) -> Option<String> {
    if !cmux_e2e::enabled() || std::env::var("MIRA_E2E_LOCAL").ok().as_deref() != Some("1") {
        return Some("set MIRA_E2E=1 and MIRA_E2E_LOCAL=1 to run the real agents on a local model".into());
    }
    for tool in tools.iter().chain(&["llama-server"]) {
        if on_path(tool).is_none() {
            return Some(format!("no `{tool}` on the PATH"));
        }
    }
    if tools.contains(&"pi") && node().is_none() {
        return Some("no `node` of 22.19 or later on the PATH, which Pi needs".into());
    }
    let model = model();
    (!model.is_file()).then(|| format!("no model at {} (set MIRA_E2E_MODEL)", model.display()))
}

/// `llama-server` on a port of its own, its log in the sandbox; killed when
/// dropped, a failed test included.
struct Llama {
    child: Child,
    port: u16,
}

/// What Qwen's chat template does with a system message that is not the
/// first, and what it does instead here.
const SYSTEM_FIRST: &str = "{{- raise_exception('System message must be at the beginning.') }}";
const SYSTEM_LATER: &str = "{{- '<|im_start|>system\\n' + content + '<|im_end|>' + '\\n' }}";

impl Llama {
    /// The server, its log and chat template in `dir`. Claude Code sends a
    /// system message mid-conversation, which Qwen's own template refuses
    /// (`500 … System message must be at the beginning.`, retried for
    /// minutes), and so does Codex: the model's template is read back, that refusal turned
    /// into a system turn, and the server started again on it. Taken from
    /// the model rather than kept here, so `MIRA_E2E_MODEL` can be another;
    /// one whose template has no such refusal keeps its own.
    fn start(dir: &Path) -> Llama {
        let first = Llama::spawn(dir, None);
        let props = first.get("/props").expect("llama-server's /props, for its chat template");
        let props: Value = serde_json::from_str(&props).expect("llama-server's /props as JSON");
        let template = props["chat_template"].as_str().expect("a chat_template in llama-server's /props");
        if !template.contains(SYSTEM_FIRST) {
            return first;
        }
        drop(first);
        let file = dir.join("chat-template.jinja");
        std::fs::write(&file, template.replace(SYSTEM_FIRST, SYSTEM_LATER)).unwrap();
        Llama::spawn(dir, Some(&file))
    }

    fn spawn(dir: &Path, template: Option<&Path>) -> Llama {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let log = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("llama.log")).unwrap();
        let mut command = Command::new(on_path("llama-server").unwrap());
        command
            .arg("-m")
            .arg(model())
            .args(["--host", "127.0.0.1", "--port", &port.to_string(), "--jinja"])
            // Thinking off: a 0.8B model can think for minutes, or for
            // ever, before it answers — or answer with thoughts alone.
            .args(["--reasoning", "off"]);
        if let Some(template) = template {
            command.arg("--chat-template-file").arg(template);
        }
        let child = command
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .expect("start llama-server");
        let llama = Llama { child, port };
        let deadline = Instant::now() + Duration::from_secs(120);
        while !llama.healthy() {
            assert!(Instant::now() < deadline, "llama-server did not come up on {port}");
            std::thread::sleep(Duration::from_millis(250));
        }
        llama
    }

    /// The body of `GET path`, when it answers 200.
    fn get(&self, path: &str) -> Option<String> {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", self.port)).ok()?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        stream.write_all(format!("GET {path} HTTP/1.0\r\nHost: localhost\r\n\r\n").as_bytes()).ok()?;
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        let (head, body) = answer.split_once("\r\n\r\n")?;
        head.starts_with("HTTP/1.1 200").then(|| body.to_string())
    }

    /// `GET /health` answers `ok` once the model is loaded.
    fn healthy(&self) -> bool {
        self.get("/health").is_some_and(|body| body.contains("\"ok\""))
    }
}

impl Drop for Llama {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A sandbox running real harnesses on the local model. The
/// sandbox goes first, then the model it talked to.
struct Local {
    sb: Sandbox,
    llama: Llama,
}

impl std::ops::Deref for Local {
    type Target = Sandbox;
    fn deref(&self) -> &Sandbox {
        &self.sb
    }
}

impl std::ops::DerefMut for Local {
    fn deref_mut(&mut self) -> &mut Sandbox {
        &mut self.sb
    }
}

/// The sandbox `name`, with the real harnesses `tools` set up as a person
/// would for a local model: Pi's `models.json` and OpenCode's provider, both
/// on the server's OpenAI-compatible endpoint, as `local/qwen`; Claude
/// Code on its Anthropic one and Codex on its Responses one, as `qwen`. None, saying why, when the test
/// cannot run here.
fn local(name: &str, tools: &[&str]) -> Option<Local> {
    if let Some(why) = missing(tools) {
        eprintln!("skipped: {why}");
        return None;
    }
    let mut sb = Sandbox::new(name);
    let llama = Llama::start(&sb.root);
    let bin = sb.root.join("bin");
    for tool in tools {
        let _ = std::fs::remove_file(bin.join(tool));
        std::os::unix::fs::symlink(on_path(tool).unwrap(), bin.join(tool)).unwrap();
    }
    // Codex installed from npm (as CI installs it) is a node script, and
    // the panes' PATH has only the sandbox's `bin` and the system's.
    if let Some(node) = on_path("node").filter(|_| tools.contains(&"codex")) {
        let _ = std::fs::remove_file(bin.join("node"));
        std::os::unix::fs::symlink(node, bin.join("node")).unwrap();
    }
    if tools.contains(&"pi") {
        set_up_pi(&sb, llama.port);
    }
    if tools.contains(&"opencode") {
        set_up_opencode(&sb, llama.port);
    }
    if tools.contains(&"claude") {
        set_up_claude(&mut sb, llama.port);
    }
    if tools.contains(&"codex") {
        set_up_codex(&sb, llama.port);
    }
    Some(Local { sb, llama })
}

/// Pi on the server as `local/qwen`, with no tools.
fn set_up_pi(sb: &Sandbox, port: u16) {
    let endpoint = format!("http://127.0.0.1:{port}/v1");
    // Where Pi's launcher looks for its own Node first.
    let pi_node = sb.home.join(".local/share/pi-node/current/bin");
    std::fs::create_dir_all(&pi_node).unwrap();
    std::os::unix::fs::symlink(node().unwrap(), pi_node.join("node")).unwrap();
    let pi = sb.home.join(".pi/agent");
    std::fs::create_dir_all(pi.join("bin")).unwrap();
    std::fs::write(
        pi.join("models.json"),
        serde_json::json!({ "providers": { "local": {
            "baseUrl": endpoint, "api": "openai-completions", "apiKey": "none", "models": [{ "id": "qwen" }]
        } } })
        .to_string(),
    )
    .unwrap();
    // No tools, for Pi as for OpenCode below: given them, the 0.8B model
    // goes off editing files instead of answering, and is still at it when
    // the reply is waited for. An empty `defaultTools` turns off every
    // built-in one.
    std::fs::write(pi.join("settings.json"), serde_json::json!({ "defaultTools": [] }).to_string()).unwrap();
    // Pi fetches `fd` and `rg` into its own `bin` on a first start, and takes
    // no message until it has: the person's, when there are, spare that.
    let theirs = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".pi/agent/bin");
    for tool in ["fd", "rg"] {
        if theirs.join(tool).is_file() {
            std::os::unix::fs::symlink(theirs.join(tool), pi.join("bin").join(tool)).unwrap();
        }
    }
}

/// OpenCode on the server as `local/qwen`, and on nothing else.
fn set_up_opencode(sb: &Sandbox, port: u16) {
    let endpoint = format!("http://127.0.0.1:{port}/v1");
    // Under the sandbox's XDG_CONFIG_HOME, which OpenCode reads rather
    // than `~/.config`. Not found, `local/qwen` names no provider, and
    // OpenCode quietly puts the role on its own hosted default model.
    let opencode_dir = sb.config.join("opencode");
    std::fs::create_dir_all(&opencode_dir).unwrap();
    std::fs::write(
        opencode_dir.join("opencode.json"),
        // The local provider alone: without `enabled_providers`, a model
        // OpenCode cannot find goes to its own hosted ones instead. No
        // tools: given them, the 0.8B model calls one again and again
        // instead of answering; without, it answers.
        serde_json::json!({
            "provider": { "local": {
                "npm": "@ai-sdk/openai-compatible", "name": "Local",
                "options": { "baseURL": endpoint, "apiKey": "none" },
                "models": { "qwen": { "name": "Qwen" } }
            } },
            "enabled_providers": ["local"],
            "tools": { "*": false }
        })
        .to_string(),
    )
    .unwrap();
    // A config OpenCode does not read leaves it its hosted models, and a
    // test could pass on one of them: none starts unless the local model
    // is all it has.
    let models = opencode(sb, &["models", "--standalone"]);
    assert_eq!(models.trim(), "local/qwen", "OpenCode's models, as the sandbox sets it up");
}

/// Claude Code on the server's Anthropic endpoint (`/v1/messages`, so a
/// base URL with no `/v1`), every model it might pick being `qwen`, and its
/// first run settled. The app's environment is built from nothing, so no
/// `ANTHROPIC_API_KEY` or `CLAUDE_CODE_OAUTH_TOKEN` of whoever runs the
/// tests reaches it; [`agent_env`] checks.
fn set_up_claude(sb: &mut Sandbox, port: u16) {
    sb.set_env("ANTHROPIC_BASE_URL", &format!("http://127.0.0.1:{port}"));
    sb.set_env("ANTHROPIC_AUTH_TOKEN", "local");
    for var in [
        "ANTHROPIC_MODEL",
        "ANTHROPIC_SMALL_FAST_MODEL",
        "ANTHROPIC_DEFAULT_HAIKU_MODEL",
        "ANTHROPIC_DEFAULT_SONNET_MODEL",
        "ANTHROPIC_DEFAULT_OPUS_MODEL",
    ] {
        sb.set_env(var, "qwen");
    }
    sb.set_env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
    // Or it installs a copy of itself, 250 MB, in the sandbox's home.
    sb.set_env("DISABLE_AUTOUPDATER", "1");
    // Without, it opens on the theme picker, then asks to trust the folder.
    let project = sb.project.canonicalize().unwrap();
    let claude = serde_json::json!({
        "hasCompletedOnboarding": true,
        "projects": { project.to_string_lossy(): { "hasTrustDialogAccepted": true } },
    });
    std::fs::write(sb.home.join(".claude.json"), claude.to_string()).unwrap();
}

/// Codex on the server's Responses endpoint (the only one it still speaks:
/// `wire_api = "chat"` is refused) as `qwen`, with no `auth.json` and none
/// of the person's: its home is the sandbox's, and the app's environment
/// has no `OPENAI_API_KEY` or `CODEX_HOME`; [`agent_env`] checks. With no
/// `[tui]` table: Codex writes its own into the file, and a second is a
/// `duplicate key` that stops it.
fn set_up_codex(sb: &Sandbox, port: u16) {
    let project = sb.project.canonicalize().unwrap();
    let codex = sb.home.join(".codex");
    std::fs::create_dir_all(&codex).unwrap();
    std::fs::write(
        codex.join("config.toml"),
        format!(
            "model = \"qwen\"\nmodel_provider = \"local\"\ncheck_for_update_on_startup = false\n\
             # The 0.8B model asks to escalate a plain `sleep` at times, and an\n\
             # approval prompt nobody answers holds the turn for good.\n\
             approval_policy = \"never\"\n\
\n\
             # A plain `codex` copies itself into the home (400 MB) and starts a\n\
             # daemon that outlives it and talks to chatgpt.com. One given `-c`,\n\
             # as Mirador gives every Codex, does not; this keeps one started\n\
             # by hand from it too. The rest would fetch plugins from there.\n\
             [features]\ndaemon_auto_start = false\nplugins = false\napps = false\n\
             plugin_discovery_prefetch = false\nremote_plugin = false\n\n\
             [analytics]\nenabled = false\n\n\
             [model_providers.local]\nname = \"local\"\nbase_url = \"http://127.0.0.1:{port}/v1\"\nwire_api = \"responses\"\n\n\
             [projects.{:?}]\ntrust_level = \"trusted\"\n",
            project
        ),
    )
    .unwrap();
}

/// Starts the role `role` beside `from`, and returns its pane.
fn start(sb: &Sandbox, role: &str, from: &str) -> String {
    sb.call(Request::AgentNew {
        role: Some(role.into()),
        harness: None,
        title: None,
        task: None,
        target: None,
        pane_id: Some(from.into()),
        host: None,
        dir: None,
        on: None,
    })["paneId"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Waits until `pane`'s screen shows its harness is up ([`pi_up`],
/// [`opencode_up`], [`claude_up`], [`codex_up`]).
fn ready(sb: &Sandbox, pane: &str, what: &str, up: fn(&str) -> bool) {
    sb.wait_for_screen(pane, &format!("{what} up in {pane}"), LONG, up);
}

/// Sends `message` to `to` with `mira agent send`, from `from`, once
/// Mirador's look at the agent's screen lets it through: no input box yet
/// while it starts, or a dialog over it, is refused, and tried again.
fn send(sb: &Sandbox, from: &str, to: &str, message: &str) {
    sb.wait_for(&format!("a send to {to}"), LONG, || {
        let (code, _, _) = sb.mira(Some(from), &["agent", "send", to, message]);
        if code == 0 {
            Some(())
        } else {
            std::thread::sleep(Duration::from_secs(1));
            None
        }
    });
}

/// Pi is up: its header, and the role's prompt file listed as context.
fn pi_up(screen: &str) -> bool {
    screen.contains("[Context]")
}

/// OpenCode is up once its input box names the model (`┃ Qwen`), not as
/// soon as the box is drawn. A prompt submitted before it has a model is
/// not sent: OpenCode opens `Connect an integration` over the box instead
/// ("Connect an integration to send prompts"), and the message is lost.
/// An answer's own line (`Helper · Qwen · 2.5 tok/s`) is not the box's,
/// so a resumed conversation is no false start.
fn opencode_up(screen: &str) -> bool {
    screen.lines().any(|l| l.trim_start().starts_with('┃') && l.contains("Qwen"))
}

/// Claude Code is up, on the token it was given: its header names the
/// model and the billing (`qwen · API Usage Billing`), which no login,
/// welcome or trust screen shows.
fn claude_up(screen: &str) -> bool {
    screen.contains("qwen · API Usage Billing")
}

/// Codex is up: its input box, which no login or trust screen shows.
fn codex_up(screen: &str) -> bool {
    screen.contains("Ask Codex")
}

/// One turn of a conversation as a harness stored it.
#[derive(Debug, Clone)]
struct Turn {
    user: bool,
    text: String,
}

/// Every Pi conversation in the sandbox, each as its turns, by session id.
fn pi_conversations(sb: &Sandbox) -> Vec<(String, Vec<Turn>)> {
    let root = sb.home.join(".pi/agent/sessions");
    let mut out = Vec::new();
    for dir in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        for file in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
            let Ok(text) = std::fs::read_to_string(file.path()) else { continue };
            let mut id = String::new();
            let mut turns = Vec::new();
            for line in text.lines() {
                let Ok(entry) = serde_json::from_str::<Value>(line) else { continue };
                if entry["type"] == "session" {
                    id = entry["id"].as_str().unwrap_or_default().to_string();
                }
                let message = &entry["message"];
                if entry["type"] != "message" || !matches!(message["role"].as_str(), Some("user" | "assistant")) {
                    continue;
                }
                turns.push(Turn { user: message["role"] == "user", text: texts(&message["content"]) });
            }
            out.push((id, turns));
        }
    }
    out
}

/// Every `.jsonl` file under `dir`, at any depth.
fn jsonl_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(jsonl_files(&path));
        } else if path.extension().is_some_and(|e| e == "jsonl") {
            out.push(path);
        }
    }
    out
}

/// Every Claude Code conversation in the sandbox, each as its turns, by
/// session id: `~/.claude/projects/<project>/<session>.jsonl`, and its
/// subagents' files below.
fn claude_conversations(sb: &Sandbox) -> Vec<(String, Vec<Turn>)> {
    let mut out = Vec::new();
    for path in jsonl_files(&sb.home.join(".claude/projects")) {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let mut id = String::new();
        let mut turns = Vec::new();
        for line in text.lines() {
            let Ok(entry) = serde_json::from_str::<Value>(line) else { continue };
            if let Some(session) = entry["sessionId"].as_str() {
                id = session.to_string();
            }
            let message = &entry["message"];
            if !matches!(entry["type"].as_str(), Some("user" | "assistant")) {
                continue;
            }
            turns.push(Turn { user: message["role"] == "user", text: texts(&message["content"]) });
        }
        out.push((id, turns));
    }
    out
}

/// Every Codex conversation in the sandbox, each as its turns, by session
/// id: `~/.codex/sessions/<y>/<m>/<d>/rollout-….jsonl`. Its own context
/// (`<environment_context>`, …) is a user turn too, and a developer's
/// message no one's.
fn codex_conversations(sb: &Sandbox) -> Vec<(String, Vec<Turn>)> {
    let mut out = Vec::new();
    for path in jsonl_files(&sb.home.join(".codex/sessions")) {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let mut id = String::new();
        let mut turns = Vec::new();
        for line in text.lines() {
            let Ok(entry) = serde_json::from_str::<Value>(line) else { continue };
            let payload = &entry["payload"];
            if entry["type"] == "session_meta" {
                id = payload["id"].as_str().unwrap_or_default().to_string();
            }
            if entry["type"] != "response_item" || payload["type"] != "message" {
                continue;
            }
            let Some(role @ ("user" | "assistant")) = payload["role"].as_str() else { continue };
            // Parts of type `input_text` and `output_text`.
            let text = payload["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            turns.push(Turn { user: role == "user", text });
        }
        out.push((id, turns));
    }
    out
}

/// The environment of each `name` (`claude`, `codex`) running in the
/// sandbox, as `ps` gives it: one line of words per process. Its program,
/// the command's first word, is `name` by its file name: a native build
/// linked into the sandbox shows as `codex`, npm's Codex as the full path
/// of the binary its `codex.js` starts (`…/vendor/<triple>/bin/codex`).
fn agent_env(sb: &Sandbox, name: &str) -> Vec<String> {
    let home = format!("HOME={}", sb.home.display());
    let out = Command::new("ps").args(["-A", "-ww", "-E", "-o", "command="]).output().expect("ps");
    let program = |l: &str| l.split(' ').next().and_then(|p| Path::new(p).file_name()).is_some_and(|f| f == name);
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| program(l) && l.split(' ').any(|w| w == home))
        .map(String::from)
        .collect()
}

/// The pane's agent as `agent list` gives it.
fn agent(sb: &Sandbox, pane: &str) -> Value {
    let agents = sb.call(Request::AgentList)["agents"].as_array().cloned().unwrap_or_default();
    agents.into_iter().find(|a| a["paneId"] == pane).unwrap_or_else(|| sb.fail(&format!("{pane} is not an agent")))
}

/// The text parts of a message's content: a string, or a list of parts of
/// which those of type `text` count.
fn texts(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter(|p| p["type"] == "text")
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// `opencode` run as the sandbox's own, on a private server, in the
/// project: what it printed.
fn opencode(sb: &Sandbox, args: &[&str]) -> String {
    let out = Command::new(on_path("opencode").unwrap())
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &sb.home)
        .env("XDG_CONFIG_HOME", &sb.config)
        .env("TERM", "dumb")
        .current_dir(&sb.project)
        .stdin(Stdio::null())
        .output()
        .expect("run opencode");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Every OpenCode conversation in the sandbox's project, each as its turns,
/// by session id: what `opencode session export` gives.
fn opencode_conversations(sb: &Sandbox) -> Vec<(String, Vec<Turn>)> {
    let list: Value = serde_json::from_str(&opencode(sb, &["session", "list", "--standalone", "--format", "json"]))
        .unwrap_or(Value::Null);
    let ids: Vec<String> =
        list.as_array().into_iter().flatten().filter_map(|s| s["id"].as_str().map(String::from)).collect();
    ids.into_iter()
        .map(|id| {
            let export: Value =
                serde_json::from_str(&opencode(sb, &["session", "export", "--standalone", &id])).unwrap_or(Value::Null);
            // `{"type": "user", "text": …}`, `{"type": "assistant", "content":
            // [parts]}`, and others (`idle`, …) that are no one's turn.
            let turns = export["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|m| match m["type"].as_str()? {
                    "user" => Some(Turn { user: true, text: m["text"].as_str().unwrap_or_default().to_string() }),
                    "assistant" => Some(Turn { user: false, text: texts(&m["content"]) }),
                    _ => None,
                })
                .collect();
            (id, turns)
        })
        .collect()
}

/// The conversations a harness keeps, as [`pi_conversations`],
/// [`opencode_conversations`], [`claude_conversations`] and
/// [`codex_conversations`] read them.
type Store = fn(&Sandbox) -> Vec<(String, Vec<Turn>)>;

/// Waits for a reply that `answers` after a user turn containing `asked`,
/// in one of the conversations `read` gives, and gives that conversation's
/// id and turns. Run out, it fails with what the store held and what
/// `pane`, the agent's, showed: a reply that never came is told apart
/// from one that went elsewhere.
fn wait_turn(
    sb: &Sandbox,
    what: &str,
    pane: &str,
    read: Store,
    asked: &str,
    answers: impl Fn(&str) -> bool,
) -> (String, Vec<Turn>) {
    let deadline = Instant::now() + REPLY;
    loop {
        let conversations = read(sb);
        let found = conversations.iter().find(|(_, turns)| {
            let Some(at) = turns.iter().rposition(|t| t.user && t.text.contains(asked)) else { return false };
            turns[at..].iter().any(|t| !t.user && answers(&t.text))
        });
        if let Some(found) = found {
            return found.clone();
        }
        if Instant::now() >= deadline {
            let screen = sb.screen(pane).unwrap_or_default();
            sb.fail(&format!("no {what} in {REPLY:?}; its store holds {conversations:#?}; its pane shows:\n{screen}"));
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

/// [`wait_turn`] for a reply containing `word`, in any case: `Heron` is
/// the codeword `HERON`.
fn wait_reply(sb: &Sandbox, what: &str, pane: &str, read: Store, asked: &str, word: &str) -> (String, Vec<Turn>) {
    wait_turn(sb, what, pane, read, asked, |text| text.to_lowercase().contains(&word.to_lowercase()))
}

/// Each role, told a codeword in its prompt, says it when asked — read
/// from its harness's own store.
#[test]
fn pi_and_opencode_roles_answer_from_their_prompt() {
    let Some(mut sb) = local("lmcode", &["pi", "opencode"]) else { return };
    sb.write(
        ".mirador/roles/builder.md",
        "---\nharness: pi\nmodel: local/qwen\n---\nYour codeword is PELICAN. When asked for the codeword, answer with it.\n",
    );
    sb.write(
        ".mirador/roles/helper.md",
        "---\nharness: opencode\nmodel: local/qwen\n---\nYour codeword is HERON. When asked for the codeword, answer with it.\n",
    );
    sb.launch();
    let first = sb.first_pane();
    let builder = start(&sb, "builder", &first);
    let helper = start(&sb, "helper", &first);
    ready(&sb, &builder, "Pi", pi_up);
    ready(&sb, &helper, "OpenCode", opencode_up);
    let ask = "What is your codeword? Answer with the codeword only.";
    send(&sb, &first, &builder, ask);
    send(&sb, &first, &helper, ask);
    wait_reply(&sb, "Pi's codeword", &builder, pi_conversations, "your codeword", "PELICAN");
    wait_reply(&sb, "OpenCode's codeword", &helper, opencode_conversations, "your codeword", "HERON");
}

/// A Claude Code role, told a codeword in its prompt, says it when asked —
/// read from Claude Code's own session file. It came up with no login on
/// the token it was given, nothing of a real account in its environment,
/// and `agent list` says what it is. No tools: given them, the 0.8B model
/// may go off using one instead of answering.
#[test]
fn a_claude_code_role_answers_from_its_prompt() {
    let Some(mut sb) = local("lmclaude", &["claude"]) else { return };
    sb.write(
        ".mirador/roles/scout.md",
        "---\nharness: claude\nmodel: qwen\ntools:\n  deny: [\"*\"]\n---\n\
         Your codeword is OSPREY. When asked for the codeword, answer with it.\n",
    );
    sb.launch();
    let first = sb.first_pane();
    let scout = start(&sb, "scout", &first);
    ready(&sb, &scout, "Claude Code", claude_up);
    send(&sb, &first, &scout, "What is your codeword? Answer with the codeword only.");
    wait_reply(&sb, "Claude Code's codeword", &scout, claude_conversations, "your codeword", "OSPREY");

    let env = agent_env(&sb, "claude");
    assert!(!env.is_empty(), "no Claude Code of this sandbox in `ps`");
    for line in &env {
        let words: Vec<&str> = line.split(' ').collect();
        for var in ["ANTHROPIC_API_KEY=", "CLAUDE_CODE_OAUTH_TOKEN="] {
            assert!(!words.iter().any(|w| w.starts_with(var)), "{var} reached Claude Code: {line}");
        }
        let base = format!("ANTHROPIC_BASE_URL=http://127.0.0.1:{}", sb.llama.port);
        assert!(words.contains(&base.as_str()), "Claude Code not on the local model: {line}");
    }
    let agent = agent(&sb, &scout);
    assert_eq!((agent["harness"].as_str(), agent["model"].as_str()), (Some("claude"), Some("qwen")), "{agent}");
}

/// A Codex role, sent a message, answers it — read from Codex's own
/// session file. Any answer: over Responses the 0.8B model mangles a word
/// it is asked to repeat (`P`, `PELIT` for `PELICAN`), so no codeword is
/// checked. It came up with no login, nothing of a real account in its
/// environment, `agent list` says what it is, and it copied no daemon
/// into its home ([`set_up_codex`]).
#[test]
fn a_codex_role_answers_a_message() {
    let Some(mut sb) = local("lmcodex", &["codex"]) else { return };
    sb.write(".mirador/roles/coder.md", "---\nharness: codex\nmodel: qwen\n---\nYou code. Answer every message briefly.\n");
    // A repository, where Codex asks whether to trust the folder.
    Command::new("git").arg("init").current_dir(&sb.project).output().unwrap();
    sb.launch();
    let first = sb.first_pane();
    let coder = start(&sb, "coder", &first);
    ready(&sb, &coder, "Codex", codex_up);
    send(&sb, &first, &coder, "Say hello.");
    wait_answer(&sb, "Codex's answer", &coder, codex_conversations, "Say hello.");

    let env = agent_env(&sb, "codex");
    assert!(!env.is_empty(), "no Codex of this sandbox in `ps`");
    for line in &env {
        for var in ["OPENAI_API_KEY=", "CODEX_HOME=", "CODEX_API_KEY="] {
            assert!(!line.split(' ').any(|w| w.starts_with(var)), "{var} reached Codex: {line}");
        }
    }
    assert!(!sb.home.join(".codex/auth.json").exists(), "Codex has a login");
    let agent = agent(&sb, &coder);
    assert_eq!((agent["harness"].as_str(), agent["model"].as_str()), (Some("codex"), Some("qwen")), "{agent}");
    let packages = sb.home.join(".codex/packages");
    assert!(!packages.exists(), "Codex copied itself into {}", packages.display());
}

/// [`wait_turn`] for any reply at all: the model's own words.
fn wait_answer(sb: &Sandbox, what: &str, pane: &str, read: Store, asked: &str) {
    wait_turn(sb, what, pane, read, asked, |text| !text.trim().is_empty());
}

/// A team of a Pi lead and an OpenCode member: each is sent a message
/// from the other's pane, gets it with the `[message from …]` header that
/// says who it is from, and answers. The sends are the test's: the 0.8B
/// model does not run `mira agent send` itself reliably.
#[test]
fn a_pi_and_opencode_team_take_messages_from_each_other() {
    let Some(mut sb) = local("lmteam", &["pi", "opencode"]) else { return };
    sb.write(".mirador/roles/builder.md", "---\nharness: pi\nmodel: local/qwen\n---\nYou build. Answer every message briefly.\n");
    sb.write(".mirador/roles/helper.md", "---\nharness: opencode\nmodel: local/qwen\n---\nYou help. Answer every message briefly.\n");
    sb.write(
        ".mirador/teams/duo.md",
        "---\nmembers:\n  - role: builder\n    lead: true\n  - role: helper\n---\nShip small.\n",
    );
    sb.launch();
    let first = sb.first_pane();
    sb.call(Request::TeamStart { title: None, skills: None, team: "duo".into(), task: None, pane_id: Some(first), host: None, dir: None, on: None, cwd: None });
    let pane = |name: &str| sb.wait_for(name, LONG, || sb.member(name).and_then(|m| m["pane"].as_str().map(String::from)));
    let (builder, helper) = (pane("builder"), pane("helper"));
    ready(&sb, &builder, "Pi", pi_up);
    ready(&sb, &helper, "OpenCode", opencode_up);
    send(&sb, &builder, "helper", "Say hello to the builder.");
    send(&sb, &helper, "builder", "Say hello to the helper.");
    wait_answer(&sb, "the helper's answer", &helper, opencode_conversations, "[message from builder");
    wait_answer(&sb, "the builder's answer", &builder, pi_conversations, "[message from helper");
}

/// A Pi role and an OpenCode role are told a number; the app quits, ending
/// them, and comes back; each is typed back on its conversation and still
/// knows the number, in the same conversation as it was told.
#[test]
fn pi_and_opencode_roles_remember_across_a_restart() {
    let Some(mut sb) = local("lmresume", &["pi", "opencode"]) else { return };
    sb.write(".mirador/roles/builder.md", "---\nharness: pi\nmodel: local/qwen\n---\nYou build. Answer briefly.\n");
    sb.write(".mirador/roles/helper.md", "---\nharness: opencode\nmodel: local/qwen\n---\nYou help. Answer briefly.\n");
    sb.launch();
    let first = sb.first_pane();
    let builder = start(&sb, "builder", &first);
    let helper = start(&sb, "helper", &first);
    ready(&sb, &builder, "Pi", pi_up);
    ready(&sb, &helper, "OpenCode", opencode_up);
    let told = "Remember this: the secret number is 4721. Reply OK.";
    send(&sb, &first, &builder, told);
    send(&sb, &first, &helper, told);
    wait_answer(&sb, "Pi's OK", &builder, pi_conversations, "secret number is 4721");
    wait_answer(&sb, "OpenCode's OK", &helper, opencode_conversations, "secret number is 4721");

    sb.quit();
    sb.launch();
    let first = sb.first_pane();
    ready(&sb, &builder, "Pi", pi_up);
    ready(&sb, &helper, "OpenCode", opencode_up);
    let ask = "What is the secret number I told you? Answer with the number only.";
    send(&sb, &first, &builder, ask);
    send(&sb, &first, &helper, ask);
    for (who, pane, read) in [("Pi", &builder, pi_conversations as Store), ("OpenCode", &helper, opencode_conversations)] {
        let (_, turns) = wait_reply(&sb, &format!("{who}'s recall"), pane, read, "secret number I told you", "4721");
        assert!(turns.iter().any(|t| t.user && t.text.contains("secret number is 4721")), "{who}: told in another conversation: {turns:?}");
    }
}

/// The id of the `<harness>:` record the session file holds, once saved.
fn saved_session(sb: &Sandbox, harness: &str) -> Option<String> {
    let file = ["Library/Application Support/Mirador", ".local/share/mirador"]
        .iter()
        .find_map(|d| std::fs::read_to_string(sb.home.join(d).join("session.json")).ok())?;
    let record = format!("\"{harness}:");
    let at = file.find(&record)? + record.len();
    Some(file[at..].split('"').next()?.to_string())
}

/// An agent's status as `agent list` gives it: null before any.
fn status_of(sb: &Sandbox, pane: &str) -> Option<Value> {
    let agents = sb.call(Request::AgentList)["agents"].as_array().cloned().unwrap_or_default();
    agents.iter().find(|a| a["paneId"] == pane).map(|a| a["status"].clone())
}

fn unread(sb: &Sandbox, pane: &str) -> bool {
    sb.snapshot()["unreadPanes"].as_array().unwrap().iter().any(|p| p == pane)
}

/// A Pi started by hand in a pane, not by Mirador, reports its session and
/// turns through the extension `mira hooks setup` installs: its session
/// recorded for resume, the pane idle after the turn, and the turn's end
/// notified.
#[test]
fn a_pi_started_by_hand_reports_its_turns_through_the_extension() {
    let Some(mut sb) = local("lmpihook", &["pi"]) else { return };
    let (code, out, err) = sb.mira(None, &["hooks", "setup"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("installed the Pi extension"), "{out}");
    sb.launch();
    let first = sb.first_pane();
    let pane = sb.call(Request::SplitPane { pane_id: Some(first.clone()), dir: cmux_protocol::SplitDir::Row, command: None })
        ["paneId"]
        .as_str()
        .unwrap()
        .to_string();
    sb.type_into(&pane, "pi --model local/qwen\n");
    // Looking at another pane, so its notification is not read on arrival.
    sb.call(Request::FocusPane { pane_id: first.clone() });

    send(&sb, &first, &pane, "Say hello.");
    let (id, _) = wait_turn(&sb, "Pi's answer", &pane, pi_conversations, "Say hello.", |text| !text.trim().is_empty());
    sb.wait_for("the turn's end notified", LONG, || unread(&sb, &pane).then_some(()));
    assert_eq!(status_of(&sb, &pane), Some(Value::from("idle")));
    let saved = sb.wait_for("its session in the session file", LONG, || saved_session(&sb, "pi"));
    assert_eq!(saved, id);
}

/// A Pi agent reports its model and context through the extension `mira
/// hooks setup` installs, and `agent activity` gives them: Pi's own
/// figures, with the totals it does not count marked as not counted.
#[test]
fn a_pi_agent_reports_its_model_and_context() {
    let Some(mut sb) = local("lmpictx", &["pi"]) else { return };
    let (code, out, err) = sb.mira(None, &["hooks", "setup"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("installed the Pi extension"), "{out}");
    sb.write(".mirador/roles/builder.md", "---\nharness: pi\nmodel: local/qwen\n---\nAnswer briefly.\n");
    sb.launch();
    let first = sb.first_pane();
    let pane = start(&sb, "builder", &first);
    ready(&sb, &pane, "Pi", pi_up);
    send(&sb, &first, &pane, "Say hello.");
    let session = sb.wait_for("Pi's context in its activity", LONG, || {
        let activity = sb.request(Request::AgentActivity { pane_id: Some(pane.clone()) }).ok()?;
        let session = activity["session"].clone();
        (session["context"].as_u64() > Some(0)).then_some(session)
    });
    assert_eq!(session["model"], "qwen", "{session}");
    assert!(session["contextWindow"].as_u64() > Some(0), "{session}");
    assert_eq!(session["contextOnly"], true, "{session}");
    assert_eq!(agent(&sb, &pane)["hasActivity"], true);
    assert_eq!(agent(&sb, &pane)["integrationMissing"], false);
}

/// A Pi installed here without Mirador's extension never reports its
/// context, and says why: its agent shows the integration missing, which
/// the app offers to set up, and `agent activity` names what to run (#277).
#[test]
fn a_pi_without_the_extension_says_it_is_missing() {
    let Some(mut sb) = local("lmpinoext", &["pi"]) else { return };
    assert!(sb.home.join(".pi/agent").is_dir(), "Pi is installed, its extension is not");
    sb.write(".mirador/roles/builder.md", "---\nharness: pi\nmodel: local/qwen\n---\nAnswer briefly.\n");
    sb.launch();
    let first = sb.first_pane();
    let pane = start(&sb, "builder", &first);
    ready(&sb, &pane, "Pi", pi_up);
    let me = agent(&sb, &pane);
    assert_eq!(me["hasActivity"], false, "{me}");
    assert_eq!(me["integrationMissing"], true, "{me}");
    let (code, out, err) = sb.mira(Some(&first), &["agent", "activity", "--pane", &pane]);
    assert_ne!(code, 0, "{out}");
    assert!(err.contains("the Pi extension is not installed") && err.contains("mira hooks setup"), "{err}");
}

/// An OpenCode agent reports its model and context through the plugin
/// `mira hooks setup` installs, as a Pi does through its extension.
#[test]
fn an_opencode_agent_reports_its_model_and_context() {
    let Some(mut sb) = local("lmocctx", &["opencode"]) else { return };
    let (code, out, err) = sb.mira(None, &["hooks", "setup"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("installed the OpenCode plugin"), "{out}");
    sb.write(".mirador/roles/helper.md", "---\nharness: opencode\nmodel: local/qwen\n---\nAnswer briefly.\n");
    sb.launch();
    let first = sb.first_pane();
    let pane = start(&sb, "helper", &first);
    ready(&sb, &pane, "OpenCode", opencode_up);
    send(&sb, &first, &pane, "Say hello.");
    let session = sb.wait_for("OpenCode's context in its activity", LONG, || {
        let activity = sb.request(Request::AgentActivity { pane_id: Some(pane.clone()) }).ok()?;
        let session = activity["session"].clone();
        (session["context"].as_u64() > Some(0)).then_some(session)
    });
    assert_eq!(session["model"], "qwen", "{session}");
    assert!(session["contextWindow"].as_u64() > Some(0), "{session}");
    assert_eq!(session["contextOnly"], true, "{session}");
    assert_eq!(agent(&sb, &pane)["hasActivity"], true);
}

/// OpenCode's TUIs share a server — by default the per-user background
/// service, which a plugin there sees with the environment of whichever
/// pane started it. Here one `opencode serve` in a pane of its own, and two
/// OpenCodes started by hand on it: the plugin `mira hooks setup` installs
/// runs in each TUI, and only the one showing the session reports it — its
/// pane idle after the turn, the turn's end notified, its session recorded
/// — while the other, sent the same events, stays as it was.
#[test]
fn opencodes_on_one_server_each_report_only_their_own_session() {
    let Some(mut sb) = local("lmochook", &["opencode"]) else { return };
    let (code, out, err) = sb.mira(None, &["hooks", "setup"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("installed the OpenCode plugin"), "{out}");
    sb.launch();
    let first = sb.first_pane();
    let split = |from: &str| {
        let pane = sb.call(Request::SplitPane { pane_id: Some(from.into()), dir: cmux_protocol::SplitDir::Row, command: None });
        pane["paneId"].as_str().unwrap().to_string()
    };
    let (server, a) = (split(&first), split(&first));
    let b = split(&server);
    // Its own server, never the person's background service: a password,
    // as `opencode serve` requires of its clients.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    sb.type_into(&server, &format!("OPENCODE_PASSWORD=e2e opencode serve --port {port}\n"));
    sb.wait_for("the OpenCode server", LONG, || std::net::TcpStream::connect(("127.0.0.1", port)).ok());
    for pane in [&a, &b] {
        sb.type_into(pane, &format!("OPENCODE_PASSWORD=e2e opencode --server http://127.0.0.1:{port}\n"));
    }
    // Looking at another pane, so a notification is not read on arrival.
    sb.call(Request::FocusPane { pane_id: first.clone() });

    send(&sb, &first, &a, "Say hello.");
    let (id, _) = wait_turn(&sb, "OpenCode's answer", &a, opencode_conversations, "Say hello.", |text| !text.trim().is_empty());
    sb.wait_for("the turn's end notified", LONG, || unread(&sb, &a).then_some(()));
    assert_eq!(status_of(&sb, &a), Some(Value::from("idle")));
    let saved = sb.wait_for("its session in the session file", LONG, || saved_session(&sb, "opencode"));
    assert_eq!(saved, id);
    assert!(!unread(&sb, &b), "the other TUI's tab stays dark");
    assert_eq!(status_of(&sb, &b), Some(Value::Null), "the other TUI says nothing");
}

/// One turn of a Codex rollout: its turn id, the user messages it ran on
/// (Codex's own context left out), and whether it has ended.
#[derive(Debug, Clone)]
struct CodexTurn {
    id: String,
    prompts: Vec<String>,
    ended: bool,
}

/// The turns of every Codex rollout in the sandbox, in order: a turn runs
/// from its `task_started` to its `task_complete` (or `turn_aborted`), and
/// a user message belongs to the turn it names, else to the one running.
fn codex_turns(sb: &Sandbox) -> Vec<CodexTurn> {
    let mut turns: Vec<CodexTurn> = Vec::new();
    for path in jsonl_files(&sb.home.join(".codex/sessions")) {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        for line in text.lines() {
            let Ok(entry) = serde_json::from_str::<Value>(line) else { continue };
            let p = &entry["payload"];
            let turn_id = p["turn_id"].as_str().map(String::from);
            match (entry["type"].as_str(), p["type"].as_str()) {
                (Some("event_msg"), Some("task_started")) => {
                    turns.push(CodexTurn { id: turn_id.unwrap_or_default(), prompts: Vec::new(), ended: false });
                }
                (Some("event_msg"), Some("task_complete" | "turn_aborted")) => {
                    if let Some(t) = turns.iter_mut().rev().find(|t| Some(&t.id) == turn_id.as_ref()) {
                        t.ended = true;
                    }
                }
                (Some("event_msg"), Some("item_completed")) if p["item"]["type"] == "UserMessage" => {
                    let said = texts(&p["item"]["content"]);
                    let turn = turns.iter_mut().rev().find(|t| turn_id.is_none() || Some(&t.id) == turn_id.as_ref());
                    if let Some(t) = turn.filter(|_| !said.starts_with('<')) {
                        t.prompts.push(said);
                    }
                }
                _ => {}
            }
        }
    }
    turns
}

/// The line of Codex's or Claude Code's input box (`› …`, `❯ …`): the last
/// line drawn with its glyph, those above being past messages.
fn input_box(screen: &str) -> String {
    let glyph = |l: &&str| l.trim_start().starts_with('›') || l.trim_start().starts_with('❯');
    screen.lines().rfind(glyph).unwrap_or_default().trim().to_string()
}

/// Waits until `pane`'s Codex has a thread Mirador recorded (`codex:<id>`
/// in the saved session): what a message is handed to it on. A Codex
/// has one from its first turn.
fn wait_thread(sb: &Sandbox) {
    let saved = sb.home.join("Library/Application Support/Mirador/session.json");
    sb.wait_for("Codex's thread recorded", LONG, || {
        std::fs::read_to_string(&saved).ok().filter(|s| s.contains("\"codex:")).map(|_| ())
    });
}

/// A Codex role, up, with no turn yet: its pane, and the shell's.
fn codex_up_fresh(name: &str) -> Option<(Local, String, String)> {
    let mut sb = local(name, &["codex"])?;
    sb.write(".mirador/roles/coder.md", "---\nharness: codex\nmodel: qwen\n---\nYou code. Answer every message briefly.\n");
    Command::new("git").arg("init").current_dir(&sb.project).output().unwrap();
    sb.launch();
    let first = sb.first_pane();
    let coder = start(&sb, "coder", &first);
    ready(&sb, &coder, "Codex", codex_up);
    Some((sb, first, coder))
}

/// [`codex_up_fresh`], then a first turn, typed (there is no thread to
/// hand it to yet), ended, and its thread recorded.
fn codex_with_a_thread(name: &str) -> Option<(Local, String, String)> {
    let (sb, first, coder) = codex_up_fresh(name)?;
    send(&sb, &first, &coder, "Reply with the word ONE.");
    sb.wait_for("the first turn to end", REPLY, || {
        codex_turns(&sb).iter().any(|t| t.ended && t.prompts.iter().any(|p| p.contains("word ONE"))).then_some(())
    });
    wait_thread(&sb);
    Some((sb, first, coder))
}

/// Sends `message` to `to` from `from` through the request, as `mira agent
/// send` does: what the app answered.
fn send_request(sb: &Sandbox, from: &str, to: &str, message: &str) -> Value {
    sb.call(Request::AgentSend {
        to: to.into(),
        message: message.into(),
        pane_id: Some(from.into()),
        force: false,
        now: false,
        card: None,
        title: None,
    })
}

/// Before its first turn a Codex has no thread to hand a message to, so
/// the message is typed, and still goes in: a turn runs on it and the
/// input box is empty again (#356).
#[test]
fn handoff_to_a_codex_with_no_thread_yet_is_typed_and_goes_in() {
    let Some((sb, first, coder)) = codex_up_fresh("lmcodexfresh") else { return };
    let sent = send_request(&sb, &first, &coder, "Reply with the word ONE.");
    assert!(sent.get("queued").is_none(), "typed at once, not queued: {sent}");
    sb.wait_for("a turn on it", REPLY, || {
        codex_turns(&sb).iter().any(|t| t.prompts.iter().any(|p| p.contains("word ONE"))).then_some(())
    });
    let screen = sb.screen(&coder).unwrap_or_default();
    assert!(!input_box(&screen).contains("word ONE"), "left in the box:\n{screen}");
}

/// A Codex with a thread is handed a message with `codex queue`, not
/// typed: a turn runs on it, its input box is empty, the message leaves
/// the count of those waiting once its turn starts, is logged as given,
/// and `send --wait` ends with that turn's end.
#[test]
fn handoff_to_an_idle_codex_is_handed_to_it() {
    let Some((sb, first, coder)) = codex_with_a_thread("lmcodexidle") else { return };
    let sent = send_request(&sb, &first, &coder, "Reply with the word ALPHA.");
    assert_eq!(sent["queued"]["why"].as_str(), Some("handed to Codex: it runs as its own turn"), "{sent}");
    let id = sent["queued"]["id"].as_u64().unwrap();
    let state = |sb: &Sandbox| sb.call(Request::AgentQueued { message_id: id });
    sb.wait_for("its turn to end", REPLY, || state(&sb)["finishedMs"].as_u64());
    let now = state(&sb);
    assert_eq!((now["handed"].as_bool(), now["deliveredMs"].is_u64()), (Some(true), true), "{now}");
    assert_eq!(agent(&sb, &coder)["queued"].as_u64(), Some(0));
    let turns = codex_turns(&sb);
    let ran = turns.iter().filter(|t| t.prompts.iter().any(|p| p.contains("word ALPHA"))).count();
    assert_eq!(ran, 1, "one turn on it: {turns:#?}");
    let screen = sb.screen(&coder).unwrap_or_default();
    assert!(!input_box(&screen).contains("ALPHA"), "left in the box:\n{screen}");
    let history = sb.mira(Some(&first), &["agent", "history", &coder]).1;
    assert!(history.contains("Reply with the word ALPHA."), "not logged as given: {history}");
    assert!(!sb.home.join(".codex/packages").exists(), "`codex queue` copied Codex into the home");

    // `send --wait`: on the end of the turn carrying it.
    let (code, out, err) =
        sb.mira(Some(&first), &["agent", "send", &coder, "--wait", "--timeout", "240", "Reply with the word BRAVO."]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("handed to Codex") && err.contains("finished"), "{out}{err}");
    let turns = codex_turns(&sb);
    let bravo = turns.iter().find(|t| t.prompts.iter().any(|p| p.contains("word BRAVO")));
    assert!(bravo.is_some_and(|t| t.ended), "the wait ended before its turn did: {turns:#?}");
}

/// A message sent while Codex works on a turn runs as a turn of its own
/// once that one ends, never inside it as a steer (#246): two turns, each
/// its own id, the message the second's prompt. The turn is long by what
/// it has to read, filler that takes the model seconds, not by a tool
/// call: given a `sleep`, the 0.8B model goes on calling `write_stdin` on
/// sessions that do not exist, and the turn never ends. The filler is long
/// enough that Codex is still reading it when the message is sent, and
/// short enough to end well inside REPLY on the macOS runner, which reads
/// some 30 tokens a second at that size: three times as much took it
/// about 300s (#391).
#[test]
fn handoff_to_a_working_codex_runs_as_its_own_turn() {
    let Some((sb, first, coder)) = codex_with_a_thread("lmcodexbusy") else { return };
    let long_ask = format!("Reply with the word SLEPT. Notes, to ignore: {}", "lorem ipsum dolor ".repeat(1000));
    send_request(&sb, &first, &coder, &long_ask);
    let long = |t: &CodexTurn| t.prompts.iter().any(|p| p.contains("word SLEPT"));
    sb.wait_for("the long turn to start", REPLY, || codex_turns(&sb).iter().any(long).then_some(()));
    sb.wait_for_screen(&coder, "Codex at work", LONG, |s| s.contains("esc to interrupt"));
    let sent = send_request(&sb, &first, &coder, "Reply with the word BETA.");
    assert_eq!(sent["queued"]["why"].as_str(), Some("handed to Codex: it runs as its own turn"), "{sent}");
    let running = codex_turns(&sb).into_iter().find(long).unwrap();
    assert!(!running.ended, "the long turn was over before the send, so this tests nothing: {running:#?}");

    // The long turn ends first, under its own bound: on a slow runner it
    // alone can take most of REPLY.
    sb.wait_for("the long turn to end", REPLY, || codex_turns(&sb).iter().any(|t| long(t) && t.ended).then_some(()));
    let beta = |t: &CodexTurn| t.prompts.iter().any(|p| p.contains("word BETA"));
    sb.wait_for("a turn on the message", REPLY, || codex_turns(&sb).iter().any(beta).then_some(()));
    let turns = codex_turns(&sb);
    let (at_long, at_beta) = (turns.iter().position(long).unwrap(), turns.iter().position(beta).unwrap());
    assert!(at_beta > at_long && turns[at_beta].id != turns[at_long].id, "{turns:#?}");
    assert!(!turns[at_long].prompts.iter().any(|p| p.contains("BETA")), "steered into the long turn: {turns:#?}");
    assert!(turns[at_beta].prompts[0].contains("word BETA"), "{turns:#?}");
}

/// A draft the person left in Codex's box stays there through a message
/// handed to it, and the message runs all the same.
#[test]
fn handoff_leaves_a_draft_in_codexs_box_alone() {
    let Some((sb, first, coder)) = codex_with_a_thread("lmcodexdraft") else { return };
    sb.type_into(&coder, "half typed draft");
    sb.wait_for_screen(&coder, "the draft in the box", LONG, |s| input_box(s).contains("half typed draft"));
    let sent = send_request(&sb, &first, &coder, "Reply with the word GAMMA.");
    assert_eq!(sent["queued"]["why"].as_str(), Some("handed to Codex: it runs as its own turn"), "{sent}");
    let gamma = |t: &CodexTurn| t.prompts.iter().any(|p| p.contains("word GAMMA"));
    sb.wait_for("its turn to end", REPLY, || codex_turns(&sb).iter().any(|t| gamma(t) && t.ended).then_some(()));
    let turns = codex_turns(&sb);
    assert!(!turns.iter().any(|t| t.prompts.iter().any(|p| p.contains("half typed draft"))), "the draft was sent: {turns:#?}");
    let screen = sb.screen(&coder).unwrap_or_default();
    assert!(input_box(&screen).contains("half typed draft"), "the draft is gone:\n{screen}");
}

/// A Codex reads working while a turn runs and idle once it ends (#357):
/// its first turn, and again after the app quits, ending it, and comes
/// back to resume its thread. The turns are long by filler to read, as in
/// [`handoff_to_a_working_codex_runs_as_its_own_turn`].
#[test]
fn a_codex_reads_working_during_its_turn() {
    let Some((mut sb, first, coder)) = codex_up_fresh("lmcodexwork") else { return };
    working_then_idle(&sb, &first, &coder, "FIRST");
    wait_thread(&sb);

    sb.quit();
    sb.launch();
    let first = sb.first_pane();
    ready(&sb, &coder, "Codex", codex_up);
    working_then_idle(&sb, &first, &coder, "SECOND");
}

/// Sends `coder` a long turn asking for `word`, and waits for its status
/// to read working, then idle, and for the turn ended in its rollout.
fn working_then_idle(sb: &Sandbox, from: &str, coder: &str, word: &str) {
    let started = Instant::now();
    send(sb, from, coder, &format!("Reply with the word {word}. Notes, to ignore: {}", "lorem ipsum dolor ".repeat(1500)));
    let status = |s: &str| (status_of(sb, coder) == Some(Value::from(s))).then_some(());
    // Not `wait_for`: run out, it says what the status was instead, and
    // what Codex showed then.
    let deadline = Instant::now() + LONG;
    while status("working").is_none() {
        if Instant::now() >= deadline {
            let screen = sb.screen(coder).unwrap_or_default();
            sb.fail(&format!("{word}: not working in {LONG:?}; agent list has {}; its pane shows:\n{screen}", agent(sb, coder)));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let working = started.elapsed();
    sb.wait_for(&format!("{word}: idle"), LONG_TURN, || status("idle"));
    let ours = |t: &CodexTurn| t.prompts.iter().any(|p| p.contains(&format!("word {word}")));
    // Idle can come from the notify or the screen a moment before Codex
    // writes the turn's end.
    sb.wait_for(&format!("{word}: its turn ended"), Duration::from_secs(5), || {
        codex_turns(sb).iter().any(|t| ours(t) && t.ended).then_some(())
    });
    eprintln!("{word}: working after {working:?}, idle after {:?}", started.elapsed());
}

/// A Claude Code role, with no tools (its role denies them).
fn claude_up_role(name: &str) -> Option<(Local, String, String)> {
    let mut sb = local(name, &["claude"])?;
    sb.write(".mirador/roles/scout.md", "---\nharness: claude\nmodel: qwen\ntools:\n  deny: [\"*\"]\n---\nAnswer every message briefly.\n");
    sb.launch();
    let first = sb.first_pane();
    let scout = start(&sb, "scout", &first);
    ready(&sb, &scout, "Claude Code", claude_up);
    Some((sb, first, scout))
}

/// A message typed into an idle Claude Code goes in: a turn runs on it,
/// and its input box is empty again.
#[test]
fn handoff_to_an_idle_claude_code_goes_in() {
    let Some((sb, first, scout)) = claude_up_role("lmclaudeidle") else { return };
    let (code, out, err) = sb.mira(Some(&first), &["agent", "send", &scout, "Reply with the word ECHO."]);
    assert_eq!(code, 0, "{out}{err}");
    wait_answer(&sb, "Claude Code's answer", &scout, claude_conversations, "word ECHO");
    let screen = sb.screen(&scout).unwrap_or_default();
    assert!(!input_box(&screen).contains("ECHO"), "left in the box:\n{screen}");
}

/// A message typed into a Claude Code at work is held by Claude Code
/// until its step ends, and not reported as left in its input box: the
/// send succeeds and the message runs. Sent as soon as the first send
/// returns and Claude Code says it is at work: the 0.8B model, given no
/// tools, ends a turn in seconds whatever it is asked, so the first
/// message carries filler that takes it seconds to read. Its answer is a
/// single word, so that the read alone makes the turn long: counting to
/// 300 instead outran REPLY on the macOS runner, which generates slowly
/// (#391).
#[test]
fn handoff_to_a_working_claude_code_is_not_called_stuck() {
    let Some((sb, first, scout)) = claude_up_role("lmclaudebusy") else { return };
    let long = format!("Reply with the word OMEGA. Notes, to ignore: {}", "lorem ipsum dolor ".repeat(1500));
    let (code, _, err) = sb.mira(Some(&first), &["agent", "send", &scout, &long]);
    assert_eq!(code, 0, "{err}");
    sb.wait_for("Claude Code at work", Duration::from_secs(10), || (agent(&sb, &scout)["status"] == "working").then_some(()));
    let (code, out, err) = sb.mira(Some(&first), &["agent", "send", &scout, "Reply with the word DELTA."]);
    let screen = sb.screen(&scout).unwrap_or_default();
    assert_eq!(code, 0, "{out}{err}\n{screen}");
    let answered = claude_conversations(&sb).into_iter().any(|(_, turns)| {
        let Some(at) = turns.iter().rposition(|t| t.user && t.text.contains("word OMEGA")) else { return false };
        turns[at..].iter().any(|t| !t.user && !t.text.trim().is_empty())
    });
    assert!(!answered, "the first turn was over before the send, so this tests nothing\n{screen}");
    // The first turn ends first, under its own bound: on a slow runner it
    // alone can take most of REPLY.
    wait_answer(&sb, "Claude Code's answer to the first", &scout, claude_conversations, "word OMEGA");
    wait_answer(&sb, "Claude Code's answer to the second", &scout, claude_conversations, "word DELTA");
}
