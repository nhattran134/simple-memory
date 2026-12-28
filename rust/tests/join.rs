//! The `join` part of `sm import catch-up` and `sm unjoin`, with a stub `claude` that logs each
//! call and gives the reply the test wrote.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use common::{sm, write};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const YES: &str = r#"{"same": true}"#;

struct Env {
    _dir: tempfile::TempDir,
    home: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let stub = dir.path().join("claude");
    write(
        &stub,
        "#!/bin/sh\ncat >> \"$SIMPLE_MEMORY_HOME/calls\"\nprintf '\\n--call--\\n' >> \"$SIMPLE_MEMORY_HOME/calls\"\n. \"$SIMPLE_MEMORY_HOME/reply.sh\"\n",
    );
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    write(
        &home.join("config.toml"),
        &format!(
            "[prompt_hook]\nclaude_bin = \"{}\"\n[automemory]\nenabled = false\n[join]\nenabled = true\n",
            stub.display()
        ),
    );
    let e = Env { _dir: dir, home };
    e.reply(&format!("echo '{YES}'"));
    e
}

impl Env {
    fn reply(&self, shell: &str) {
        write(&self.home.join("reply.sh"), shell);
    }

    /// Notes saved long ago (their ids hold the time), one per (n, repo, tag, body).
    fn notes(&self, rows: &[(u8, &str, &str, &str)]) {
        let lines: String = rows
            .iter()
            .map(|(n, repo, tag, body)| {
                let hash: String = Sha256::digest(body)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                json!({
                    "id": id(*n), "repo": repo, "kind": "fact", "title": body, "body": body,
                    "refs": format!("src/{n}.rs"), "tags": format!("t{n}"), "source": "",
                    "tag": tag, "evidence": "seen", "as_of": format!("2026-01-0{n}T10:00:00+00:00"),
                    "status": "active", "superseded_by": null, "content_hash": hash,
                })
                .to_string()
                    + "\n"
            })
            .collect();
        let file = self.home.join("notes.jsonl");
        write(&file, &lines);
        let (code, _, err) = sm(&self.home, &["import", "jsonl", file.to_str().unwrap()]);
        assert_eq!(code, 0, "{err}");
    }

    /// The join part's row of one catch-up.
    fn catch_up(&self) -> Value {
        sm(&self.home, &["import", "catch-up", "--quiet"]);
        let log = std::fs::read_to_string(self.home.join("catchup.log")).unwrap();
        let row: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
        row["parts"]["join"].clone()
    }

    fn calls(&self) -> usize {
        std::fs::read_to_string(self.home.join("calls"))
            .map_or(0, |s| s.matches("--call--").count())
    }

    fn show(&self, id: &str) -> Value {
        let (code, out, err) = sm(&self.home, &["show", id, "--format", "json"]);
        assert_eq!(code, 0, "{err}");
        serde_json::from_str::<Value>(&out).unwrap()[0].clone()
    }

    fn active(&self) -> Vec<String> {
        let (_, out, _) = sm(&self.home, &["export", "--all"]);
        out.lines()
            .map(|l| {
                serde_json::from_str::<Value>(l).unwrap()["id"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect()
    }

    /// The id of the one joined note.
    fn joined(&self) -> String {
        let (code, out, err) = sm(&self.home, &["unjoin"]);
        assert_eq!((code, out.lines().count()), (0, 1), "{out}{err}");
        out.split(' ').next().unwrap().to_string()
    }

    fn forget_retry(&self) {
        std::fs::remove_file(self.home.join("join-state.json")).unwrap();
    }
}

fn id(n: u8) -> String {
    format!("m_01J0000000000000000000000{n}")
}

const OLD: &str = "The anvil loader retries a timeout twice, see the queue log";
const NEW: &str = "The anvil loader retries a timeout three times since the queue fix";
const OTHER: &str = "Billing exports run at midnight";

fn two_alike() -> Env {
    let e = env();
    e.notes(&[
        (1, "anvil", "assumed", OLD),
        (2, "anvil", "verified", NEW),
        (3, "anvil", "verified", OTHER),
    ]);
    e
}

#[test]
fn two_notes_become_one_that_keeps_both_texts_and_unjoin_puts_them_back() {
    let e = two_alike();
    let before = (e.show(&id(1)), e.show(&id(2)));
    let row = e.catch_up();
    assert_eq!(
        row["counts"],
        json!({"similar": 1, "joined": 1, "unanswered": 0})
    );
    assert_eq!(e.calls(), 2, "asked twice");

    let joined = e.joined();
    assert_eq!(e.active().len(), 2);
    let j = e.show(&joined);
    assert_eq!(j["title"], NEW);
    assert_eq!(
        j["body"],
        format!(
            "{NEW}\n\nOlder version ({}, assumed 2026-01-01); where it disagrees, the text above is newer:\n{OLD}",
            id(1)
        )
    );
    let time =
        |n: &Value| chrono::DateTime::parse_from_rfc3339(n["as_of"].as_str().unwrap()).unwrap();
    assert_eq!(time(&j), time(&before.1));
    assert_eq!(j["tag"], "verified");
    for (field, value) in [
        ("refs", "src/1.rs"),
        ("refs", "src/2.rs"),
        ("tags", "t1"),
        ("tags", "t2"),
    ] {
        assert!(j[field].to_string().contains(value), "{j}");
    }
    for n in [1, 2] {
        assert_eq!(e.show(&id(n))["superseded_by"], json!(joined));
    }
    // the older note's own words find the joined note
    let (_, found, _) = sm(&e.home, &["query", "loader queue log", "--repo", "anvil"]);
    assert!(found.contains(&joined), "{found}");

    let (code, out, err) = sm(&e.home, &["unjoin", &joined]);
    assert_eq!(
        (code, out),
        (
            0,
            format!("{joined} is undone; active again: {}, {}\n", id(1), id(2))
        ),
        "{err}"
    );
    assert_eq!((e.show(&id(1)), e.show(&id(2))), before);
    assert_eq!(e.active(), [id(1), id(2), id(3)]);
    // the pair stays apart from now on
    assert_eq!(e.catch_up()["counts"]["similar"], 0);
    assert_eq!(e.calls(), 2);
    assert_eq!(sm(&e.home, &["doctor"]).0, 0);
}

#[test]
fn it_is_off_by_default() {
    let e = two_alike();
    let config = std::fs::read_to_string(e.home.join("config.toml")).unwrap();
    write(
        &e.home.join("config.toml"),
        config.split("[join]").next().unwrap(),
    );
    assert_eq!(e.catch_up()["counts"], json!({"skipped": 1}));
    assert_eq!(e.calls(), 0);
}

#[test]
fn one_no_keeps_the_notes_apart_for_good() {
    let e = two_alike();
    // yes to the first call, no to the second
    e.reply(
        "if [ $(grep -c -- --call-- \"$SIMPLE_MEMORY_HOME/calls\") = 1 ]; then echo '{\"same\": true}'; else echo '{\"same\": false}'; fi",
    );
    let row = e.catch_up();
    assert_eq!(
        row["counts"],
        json!({"similar": 1, "joined": 0, "unanswered": 0})
    );
    assert_eq!(e.active().len(), 3);
    assert_eq!(e.catch_up()["counts"]["similar"], 0);
    assert_eq!(e.calls(), 2);
}

#[test]
fn a_failed_call_or_a_stand_in_joins_nothing_and_waits() {
    let e = two_alike();
    e.reply("echo 'limit reached' >&2; exit 1");
    let row = e.catch_up();
    assert_eq!(row["ok"], false);
    assert!(
        row["error"].as_str().unwrap().contains("limit reached"),
        "{row}"
    );
    // no new call within the hour, and no failure either
    assert_eq!(e.catch_up()["ok"], true);
    assert_eq!(e.calls(), 1);

    e.forget_retry();
    e.reply(&format!(
        "echo '{YES}'; echo 'sm-llm: claude exited 1; answered by agy some-model' >&2"
    ));
    let row = e.catch_up();
    assert_eq!(
        (row["ok"].clone(), row["counts"].clone()),
        (
            json!(true),
            json!({"similar": 1, "joined": 0, "unanswered": 1})
        )
    );
    assert_eq!(e.active().len(), 3);
    assert_eq!(e.catch_up()["counts"]["similar"], 0);
    assert_eq!(e.calls(), 2);

    // once it answers again, the same pair is asked about
    e.forget_retry();
    e.reply(&format!("echo '{YES}'"));
    assert_eq!(e.catch_up()["counts"]["joined"], 1);
}

#[test]
fn a_note_of_today_is_left_to_its_agent() {
    let e = env();
    e.notes(&[(1, "anvil", "assumed", OLD)]);
    common::put(&e.home, &[NEW, "--tag", "assumed", "--repo", "anvil"]);
    assert_eq!(e.catch_up()["counts"]["similar"], 0);
    assert_eq!((e.active().len(), e.calls()), (2, 0));
}

#[test]
fn a_note_that_changes_while_the_model_thinks_is_not_joined() {
    let e = two_alike();
    e.reply(&format!(
        "\"{}\" retire {} >/dev/null; echo '{YES}'",
        env!("CARGO_BIN_EXE_sm"),
        id(1)
    ));
    // the second call finds the note retired and fails nothing
    let row = e.catch_up();
    assert_eq!(
        (row["ok"].clone(), row["counts"]["joined"].clone()),
        (json!(true), json!(0))
    );
    assert_eq!(e.active(), [id(2), id(3)]);
}

#[test]
fn unjoin_refuses_what_it_cannot_undo_and_two_undos_turn_joining_off() {
    let e = env();
    let config = std::fs::read_to_string(e.home.join("config.toml")).unwrap();
    e.notes(&[
        (1, "anvil", "assumed", OLD),
        (2, "anvil", "verified", NEW),
        (
            3,
            "forge",
            "verified",
            "Deploys to the staging cluster need the vpn on",
        ),
        (
            4,
            "forge",
            "verified",
            "Deploys to the staging cluster need the vpn and a token",
        ),
    ]);
    assert_eq!(e.catch_up()["counts"]["joined"], 2);
    let (_, list, _) = sm(&e.home, &["unjoin"]);
    let ids: Vec<&str> = list.lines().map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(ids.len(), 2, "{list}");

    let (code, _, err) = sm(&e.home, &["unjoin", &id(1)]);
    assert_eq!(code, 1);
    assert!(err.contains("no longer active"), "{err}");
    let plain = common::put(&e.home, &[OTHER, "--tag", "assumed", "--repo", "anvil"]);
    let (code, _, err) = sm(&e.home, &["unjoin", &plain]);
    assert_eq!(code, 1);
    assert!(err.contains("is not a joined note"), "{err}");
    assert_eq!(sm(&e.home, &["unjoin", "m_none"]).0, 1);

    // a note the joined one replaced since then points at the newer note after the undo
    assert_eq!(sm(&e.home, &["supersede", &plain, ids[0]]).0, 0);
    let (_, out, _) = sm(&e.home, &["unjoin", ids[0]]);
    assert!(!out.contains("joining is off"), "{out}");
    let newer = e.show(&plain)["superseded_by"]
        .as_str()
        .unwrap()
        .to_string();
    assert!([id(2), id(4)].contains(&newer), "{newer}");

    let (_, out, _) = sm(&e.home, &["unjoin", ids[1]]);
    assert!(out.contains("joining is off now"), "{out}");
    assert_eq!(e.active(), [id(1), id(2), id(3), id(4)]);
    e.forget_retry();
    assert_eq!(e.catch_up()["counts"], json!({"stopped": 1}));
    write(
        &e.home.join("config.toml"),
        &format!("{config}stop_after_undos = 3\n"),
    );
    // on again, and what was parted stays apart
    assert_eq!(
        e.catch_up()["counts"],
        json!({"similar": 0, "joined": 0, "unanswered": 0})
    );
}

#[test]
fn an_amended_joined_note_is_no_longer_undone() {
    let e = two_alike();
    e.catch_up();
    let joined = e.joined();
    let (_, out, _) = sm(&e.home, &["amend", &joined, "--add-tags", "extra"]);
    let copy = out
        .split_whitespace()
        .find(|w| w.starts_with("m_") && *w != joined)
        .unwrap_or_else(|| panic!("{out}"));
    let (code, _, err) = sm(&e.home, &["unjoin", copy]);
    assert_eq!(code, 1);
    assert!(err.contains("changed after the join"), "{err}");
    assert_eq!(sm(&e.home, &["unjoin"]).1, "");
}

/// The one joined note of `two_alike` and its environment.
fn one_joined() -> (Env, String) {
    let e = two_alike();
    assert_eq!(e.catch_up()["counts"]["joined"], 1);
    let joined = e.joined();
    (e, joined)
}

#[test]
fn unjoin_keeps_what_was_done_by_hand_since_the_join() {
    // the older text was saved again: that copy stands for the older note
    let (e, joined) = one_joined();
    let again = common::put(&e.home, &[OLD, "--tag", "assumed", "--repo", "anvil"]);
    let (code, _, err) = sm(&e.home, &["unjoin", &joined]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(e.active(), [id(2), id(3), again.clone()]);
    assert_eq!(e.show(&id(1))["superseded_by"], json!(again));

    // the newer note was replaced by hand: it stays replaced
    let (e, joined) = one_joined();
    assert_eq!(sm(&e.home, &["supersede", &id(2), &id(3)]).0, 0);
    assert_eq!(sm(&e.home, &["unjoin", &joined]).0, 0);
    assert_eq!(e.active(), [id(1), id(3)]);
    assert_eq!(e.show(&id(2))["superseded_by"], json!(id(3)));
}

#[test]
fn joins_of_joins_are_undone_from_the_last_one() {
    let e = env();
    let third = "The anvil loader retries a timeout four times since the queue fix";
    e.notes(&[(1, "anvil", "verified", OLD), (2, "anvil", "verified", NEW)]);
    e.catch_up();
    let first = e.joined();
    // a day later: the joined note has settled too, next to a third note
    let settled = id(4);
    let db = common::open(&e.home);
    db.execute("UPDATE items SET id = ?1 WHERE id = ?2", [&settled, &first])
        .unwrap();
    db.execute(
        "UPDATE items SET superseded_by = ?1 WHERE superseded_by = ?2",
        [&settled, &first],
    )
    .unwrap();
    drop(db);
    e.notes(&[(5, "anvil", "verified", third)]);
    assert_eq!(e.catch_up()["counts"]["joined"], 1);
    let last = e.joined();
    let body = e.show(&last)["body"].to_string();
    assert!([OLD, NEW, third].iter().all(|t| body.contains(t)), "{body}");

    assert_eq!(
        sm(&e.home, &["unjoin", &settled]).0,
        1,
        "not the active one"
    );
    assert_eq!(sm(&e.home, &["unjoin", &last]).0, 0);
    assert_eq!(e.active(), [settled.clone(), id(5)]);
    assert_eq!(sm(&e.home, &["unjoin", &settled]).0, 0);
    assert_eq!(e.active(), [id(1), id(2), id(5)]);
}

#[test]
fn a_pair_that_was_parted_stays_apart_after_an_amend() {
    let (e, joined) = one_joined();
    assert_eq!(sm(&e.home, &["unjoin", &joined]).0, 0);
    assert_eq!(sm(&e.home, &["amend", &id(1), "--add-tags", "seen"]).0, 0);
    // the amended copy, a day later
    let db = common::open(&e.home);
    let copy: String = db
        .query_row(
            "SELECT superseded_by FROM items WHERE id = ?",
            [id(1)],
            |r| r.get(0),
        )
        .unwrap();
    db.execute("UPDATE items SET id = ?1 WHERE id = ?2", [&id(4), &copy])
        .unwrap();
    db.execute(
        "UPDATE items SET superseded_by = ?1 WHERE superseded_by = ?2",
        [&id(4), &copy],
    )
    .unwrap();
    drop(db);
    let row = e.catch_up();
    assert_eq!(
        (row["ok"].clone(), row["counts"]["similar"].clone()),
        (json!(true), json!(0))
    );
    assert_eq!(e.active(), [id(2), id(3), id(4)]);
}

#[test]
fn a_join_that_would_cut_text_or_fails_half_way_changes_nothing() {
    let e = env();
    let (old, new) = (
        format!("{OLD} </private> end"),
        format!("{NEW} <private> start"),
    );
    e.notes(&[
        (1, "anvil", "assumed", &old),
        (2, "anvil", "verified", &new),
    ]);
    let row = e.catch_up();
    assert_eq!(
        (row["ok"].clone(), row["counts"]["joined"].clone()),
        (json!(true), json!(0))
    );
    assert_eq!(e.active(), [id(1), id(2)]);

    let e = two_alike();
    let block = format!(
        "CREATE TRIGGER block BEFORE UPDATE OF superseded_by ON items WHEN OLD.id = '{}' \
         BEGIN SELECT RAISE(ABORT, 'blocked'); END",
        id(1)
    );
    common::open(&e.home).execute_batch(&block).unwrap();
    let row = e.catch_up();
    assert!(row["error"].as_str().unwrap().contains("blocked"), "{row}");
    assert_eq!(e.active(), [id(1), id(2), id(3)]);
}

#[test]
fn one_run_looks_at_five_notes() {
    let e = env();
    let bodies: Vec<String> = (1..=7)
        .map(|n| format!("topic{n} alone{n} word{n}"))
        .collect();
    let rows: Vec<_> = (1..=7)
        .map(|n| (n, "anvil", "verified", bodies[n as usize - 1].as_str()))
        .collect();
    e.notes(&rows);
    for last in [5, 7] {
        e.catch_up();
        let state = std::fs::read_to_string(e.home.join("join-state.json")).unwrap();
        assert!(state.contains(&id(last)), "{state}");
    }
}
