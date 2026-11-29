//! `mira agent send` against a stand-in for the app: what it exits with,
//! and whether `--wait` goes on to wait, as the app answers the send — or,
//! for a message it queued, as it answers when that went in.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

const MIRA: &str = env!("CARGO_BIN_EXE_mira");

/// An endpoint of this test's own, as the app's would be.
fn endpoint(name: &str) -> PathBuf {
    let name = format!("mira-send-test-{}-{name}", std::process::id());
    if cfg!(windows) {
        PathBuf::from(format!(r"\\.\pipe\{name}"))
    } else {
        let path = std::env::temp_dir().join(format!("{name}.sock"));
        let _ = std::fs::remove_file(&path);
        path
    }
}

/// Serves `at` as the app would: each request whose `cmd` is in `answers`
/// with what is given there (`ok` and `data`, or `ok` false and `error`),
/// anything else (`agent wait`'s polls) with no agents. The requests it
/// got, by their `cmd`.
fn fake_app(at: &std::path::Path, answers: Vec<(&'static str, Value)>) -> Arc<Mutex<Vec<String>>> {
    let listener = cmux_core::transport::bind(at).unwrap();
    let got = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&got);
    std::thread::spawn(move || {
        while let Ok(stream) = listener.accept() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let req: Value = serde_json::from_str(&line).unwrap();
            let cmd = req["cmd"].as_str().unwrap_or_default().to_string();
            let mut answer = answers
                .iter()
                .find(|(c, _)| *c == cmd)
                .map_or_else(|| json!({ "ok": true, "data": { "agents": [] } }), |(_, a)| a.clone());
            answer["id"] = req["id"].clone();
            log.lock().unwrap().push(cmd);
            let _ = writeln!(reader.get_mut(), "{answer}");
            let _ = reader.get_mut().flush();
        }
    });
    got
}

/// `mira agent send worker hello` and `extra`, to the app at `at`: its
/// exit code and what it said on stderr.
fn send(at: &std::path::Path, extra: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(MIRA)
        .args(["agent", "send", "worker", "hello"])
        .args(extra)
        .env(cmux_core::ipc::SOCKET_ENV, at)
        .env_remove("MIRA_PANE")
        .output()
        .unwrap();
    (out.status.code(), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn sent(data: Value) -> Vec<(&'static str, Value)> {
    vec![("agent_send", json!({ "ok": true, "data": data }))]
}

const UNCONFIRMED: &str = "Enter was pressed, but its screen could not be read to see the message go";
const UNSUBMITTED: &str = "the message was typed but not submitted: it was still in its input box after 3 Enters";

/// Enter pressed, but the screen could not be read to see the message go:
/// said on stderr, exit 4 — a code `agent wait` does not use — and with
/// --wait, no wait at all.
#[test]
fn an_unconfirmed_send_exits_4_and_is_not_waited_on() {
    let note = format!("worker: {UNCONFIRMED}");
    let at = endpoint("unconfirmed");
    let got = fake_app(&at, sent(json!({ "paneId": "p1", "outcome": "unconfirmed", "note": note })));

    let (code, stderr) = send(&at, &[]);
    assert_eq!(code, Some(4), "{stderr}");
    assert!(stderr.contains(&note), "{stderr}");

    let (code, stderr) = send(&at, &["--wait", "--timeout", "5"]);
    assert_eq!(code, Some(4), "{stderr}");
    assert!(stderr.contains(&note), "{stderr}");
    assert_eq!(*got.lock().unwrap(), ["agent_send", "agent_send"], "it waited");
}

/// Typed but left in the box: the app refuses the send with why, and it
/// exits 1, not waited on.
#[test]
fn an_unsubmitted_send_exits_1() {
    let error = format!("worker: {UNSUBMITTED}");
    let at = endpoint("unsubmitted");
    let got = fake_app(&at, vec![("agent_send", json!({ "ok": false, "error": error }))]);
    let (code, stderr) = send(&at, &["--wait", "--timeout", "5"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains(&error), "{stderr}");
    assert_eq!(*got.lock().unwrap(), ["agent_send"]);
}

/// Seen to go: exit 0, and --wait waits — here on an agent the stand-in
/// lists as gone, so `agent wait`'s 3.
#[test]
fn a_submitted_send_exits_0_or_waits() {
    let at = endpoint("submitted");
    let got = fake_app(&at, sent(json!({ "paneId": "p1", "outcome": "submitted" })));
    assert_eq!(send(&at, &[]).0, Some(0));
    assert_eq!(send(&at, &["--wait", "--timeout", "5"]).0, Some(3));
    assert_eq!(*got.lock().unwrap(), ["agent_send", "agent_send", "agent_list"]);
}

/// Queued behind the person's draft, then typed: --wait exits as a message
/// typed at once would have, by what came of it — 4 unconfirmed, not
/// waited on; 1 not submitted; submitted, on to `agent wait`. Without
/// --wait the queue is all it says.
#[test]
fn a_queued_message_exits_as_it_went_once_delivered() {
    let queued = json!({ "paneId": "p1", "queued": { "id": 7, "ahead": 0, "why": "the person has a draft in its pane" } });
    let delivered = |outcome: &str, note: Option<&str>| {
        json!({ "ok": true, "data": { "ahead": null, "deliveredMs": 1, "outcome": outcome, "note": note } })
    };
    for (outcome, note, code, then) in [
        ("unconfirmed", Some(UNCONFIRMED), 4, None),
        ("unsubmitted", Some(UNSUBMITTED), 1, None),
        ("submitted", None, 3, Some("agent_list")),
    ] {
        let at = endpoint(&format!("queued-{outcome}"));
        let got = fake_app(&at, vec![("agent_send", json!({ "ok": true, "data": queued })), ("agent_queued", delivered(outcome, note))]);
        let (exit, stderr) = send(&at, &["--wait", "--timeout", "5"]);
        assert_eq!(exit, Some(code), "{outcome}: {stderr}");
        if let Some(note) = note {
            assert!(stderr.contains(&format!("worker: {note}")), "{outcome}: {stderr}");
        }
        let mut asked = vec!["agent_send", "agent_queued"];
        asked.extend(then);
        assert_eq!(*got.lock().unwrap(), asked, "{outcome}");
    }

    let at = endpoint("queued");
    let got = fake_app(&at, vec![("agent_send", json!({ "ok": true, "data": queued }))]);
    assert_eq!(send(&at, &[]).0, Some(0));
    assert_eq!(*got.lock().unwrap(), ["agent_send"]);
}

/// A queued message submitted, its agent idle since `since`, as the app
/// tells it: its last Enter went at 1600 (`deliveredMs`), and what came of
/// it was published once that Enter was checked, at 2000. `send --wait`'s
/// exit code and what it said.
fn wait_on_a_queued_message(name: &str, since: u64) -> (Option<i32>, String) {
    let queued = json!({ "paneId": "p1", "queued": { "id": 7, "ahead": 0, "why": "the person has a draft in its pane" } });
    let at = endpoint(name);
    fake_app(
        &at,
        vec![
            ("agent_send", json!({ "ok": true, "data": queued })),
            ("agent_queued", json!({ "ok": true, "data": { "ahead": null, "deliveredMs": 1600, "outcome": "submitted" } })),
            ("agent_list", json!({ "ok": true, "data": { "agents": [{ "paneId": "p1", "status": "idle", "sinceMs": since }] } })),
        ],
    );
    send(&at, &["--wait", "--timeout", "2"])
}

/// A turn that ends while its Enter is still being checked — its Stop at
/// 1900, after the Enter at 1600, before the check ended at 2000 — is the
/// message's own: `--wait` ends on it.
#[test]
fn a_queued_message_whose_turn_ends_while_its_enter_is_checked_is_waited_for() {
    let (code, stderr) = wait_on_a_queued_message("ends-in-check", 1900);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stderr.contains("finished"), "{stderr}");
}

/// An idle from before the message's Enter is the turn before it, not its
/// own: `--wait` goes on waiting, and runs out.
#[test]
fn an_idle_from_before_a_queued_messages_enter_is_not_its_turn() {
    let (code, stderr) = wait_on_a_queued_message("idle-before", 1500);
    assert_eq!(code, Some(124), "{stderr}");
}
