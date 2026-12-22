//! Outside any git repo, `sm query` and the prompt hook search every repo; agy keeps the
//! `global` + `unassigned` scope there. Made-up names, isolated scratch homes.

mod common;

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::{git, put, scratch, write};
use serde_json::{Value, json};

const EVERY_REPO: [&str; 4] = ["anvil", "global", "globex", "unassigned"];
const NO_REPO: [&str; 2] = ["global", "unassigned"];
const IN_ANVIL: [&str; 3] = ["anvil", "global", "unassigned"];

/// A store with one kiwi note per repo, a plain folder and a git repo `anvil`.
fn setup(cfg: &str) -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let (d, home) = scratch();
    for repo in EVERY_REPO {
        put(
            &home,
            &[
                "--repo",
                repo,
                "--tag",
                "prior",
                &format!("kiwi harvest in {repo}"),
            ],
        );
    }
    write(
        &home.join("config.toml"),
        &format!("[catch_up]\nenabled = false\n{cfg}"),
    );
    let (plain, anvil) = (d.path().join("plain"), d.path().join("anvil"));
    std::fs::create_dir_all(&plain).unwrap();
    git(&["init", "-q", anvil.to_str().unwrap()]);
    (d, home, plain, anvil)
}

fn run(home: &Path, cwd: &Path, args: &[&str], agy_shell: bool, stdin: &str) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sm"));
    cmd.args(args)
        .current_dir(cwd)
        .env("HOME", home.parent().unwrap())
        .env("SIMPLE_MEMORY_HOME", home)
        .env_remove("SM_PROMPT_HOOK")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .env_remove("ANTIGRAVITY_AGENT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if agy_shell {
        cmd.env("ANTIGRAVITY_AGENT", "1");
    }
    let mut child = cmd.spawn().expect("spawn sm");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().expect("wait sm");
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{err}");
    String::from_utf8(out.stdout).unwrap()
}

/// (the repos of the results, sorted; the `scope` the answer reports).
fn query(home: &Path, cwd: &Path, extra: &[&str], agy_shell: bool) -> (Vec<String>, Value) {
    let args = [&["query", "kiwi harvest", "--format", "json"], extra].concat();
    let v: Value = serde_json::from_str(&run(home, cwd, &args, agy_shell, "")).unwrap();
    let mut repos: Vec<String> = v["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["repo"].as_str().unwrap().to_string())
        .collect();
    repos.sort();
    (repos, v["scope"].clone())
}

/// The repos whose note the hook put in the prompt, sorted.
fn hook(home: &Path, cwd: &Path, harness: &str) -> Vec<&'static str> {
    // a new conversation each time: agy's hook skips a repeat of the last prompt in one
    let turn = std::fs::read_to_string(home.join("hook.log")).map_or(0, |t| t.lines().count());
    let payload = json!({
        "prompt": "kiwi harvest kiwi", "cwd": cwd, "conversationId": format!("c{turn}"),
    })
    .to_string();
    let args = ["hook", "prompt", "--harness", harness];
    let out = run(home, cwd, &args, false, &payload);
    EVERY_REPO
        .into_iter()
        .filter(|r| out.contains(&format!("kiwi harvest in {r}")))
        .collect()
}

#[test]
fn query_outside_git_searches_every_repo_except_in_an_agy_shell() {
    let (_d, home, plain, anvil) = setup("");
    let (repos, scope) = query(&home, &plain, &[], false);
    assert_eq!(repos, EVERY_REPO);
    assert_eq!(scope, json!({"repo": null, "all_repos": true}));

    let (repos, scope) = query(&home, &plain, &[], true);
    assert_eq!(repos, NO_REPO);
    assert_eq!(scope, json!({"repo": "unassigned", "all_repos": false}));

    // --repo and a cwd in a git repo stay as narrow as before
    assert_eq!(
        query(&home, &plain, &["--repo", "unassigned"], false).0,
        NO_REPO
    );
    assert_eq!(query(&home, &anvil, &[], false).0, IN_ANVIL);
    // agy can still ask for every repo
    assert_eq!(query(&home, &plain, &["--all"], true).0, EVERY_REPO);
}

#[test]
fn hook_outside_git_searches_every_repo_except_for_agy_on_each_search_path() {
    let (d, home, plain, anvil) = setup("");
    let claude = d.path().join("fake-claude.sh");
    write(&claude, "#!/bin/sh\ncat >/dev/null\necho 'kiwi harvest'\n");
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let bin = format!("claude_bin = \"{}\"\n", claude.display());
    for (path, keys) in [
        ("local", "model = \"none\"\n".to_string()),
        ("haiku", bin.clone()),
        ("haiku", format!("{bin}min_idf = 0.0\n")),
    ] {
        write(
            &home.join("config.toml"),
            &format!("[catch_up]\nenabled = false\n[prompt_hook]\n{keys}"),
        );
        assert_eq!(hook(&home, &plain, "claude"), EVERY_REPO, "{path} {keys}");
        assert_eq!(hook(&home, &plain, "agy"), NO_REPO, "{path} {keys}");
        assert_eq!(hook(&home, &anvil, "claude"), IN_ANVIL, "{path} {keys}");
        assert_eq!(hook(&home, &anvil, "agy"), IN_ANVIL, "{path} {keys}");
        let log = std::fs::read_to_string(home.join("hook.log")).unwrap();
        let row: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
        assert_eq!(row["path"], json!(path));
    }
}

#[test]
fn a_repo_that_git_cannot_read_keeps_the_narrow_scope() {
    let (_d, home, _, anvil) = setup("[prompt_hook]\nmodel = \"none\"\n");
    write(&anvil.join(".git/HEAD"), "");
    let sub = anvil.join("src");
    std::fs::create_dir_all(&sub).unwrap();
    for cwd in [&anvil, &sub] {
        assert_eq!(query(&home, cwd, &[], false).0, NO_REPO);
        assert_eq!(hook(&home, cwd, "claude"), NO_REPO);
    }
}

#[test]
fn mcp_query_outside_git_searches_every_repo_except_with_the_agy_marker() {
    let (_d, home, plain, _) = setup("");
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "memory_query", "arguments": {"query": "kiwi harvest"}}});
    let init = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
        "params": {"protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "t", "version": "1"}}});
    let ready = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    for (agy, want) in [(false, &EVERY_REPO[..]), (true, &NO_REPO[..])] {
        let out = run(
            &home,
            &plain,
            &["mcp"],
            agy,
            &format!("{init}\n{ready}\n{call}\n"),
        );
        let found: Vec<&str> = EVERY_REPO
            .into_iter()
            .filter(|r| out.contains(&format!("kiwi harvest in {r}")))
            .collect();
        assert_eq!(found, want, "{out}");
    }
}

#[test]
fn hook_outside_git_keeps_the_automatic_scope_bias() {
    // three notes tie on their words, so only the bias of the named project puts its note first
    let (_d, home, plain, _) = setup(
        "[prompt_hook]\nmodel = \"none\"\nlimit = 1\n[prompt_hook.projects]\nGLX = \"Globex\"\n\
         [scopes]\n\"acme/GLX\" = [\"repo:globex\"]\n",
    );
    let payload = json!({"prompt": "GLX kiwi harvest", "cwd": plain}).to_string();
    let out = run(&home, &plain, &["hook", "prompt"], false, &payload);
    assert!(out.contains("kiwi harvest in globex"), "{out}");
}
