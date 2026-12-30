//! The Git panel's routes, exercised against the real `git` binary.
//!
//! Every case here builds a throwaway repository on disk, seeds it with real
//! commits, and calls the route handlers themselves — nothing is stubbed and
//! no git output is invented. The repositories are made under the crate's own
//! target directory, both because that is inside the home directory
//! `validate_path_security` insists on and because it is thrown away with the
//! rest of the build.

use atelier::routes::git;
// The routes' own extractors: a request they cannot read is refused in the
// file's own shape rather than the framework's plain text (bw-8dp8.8).
use atelier::routes::git::{GitJson, GitQuery};
use axum::body::to_bytes;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::DateTime;
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use tempfile::TempDir;

// ----------------------------------------------------------------------------
// Building a throwaway project
// ----------------------------------------------------------------------------

/// An empty directory that goes away with the test.
fn scratch() -> TempDir {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("git-panel");
    fs::create_dir_all(&base).expect("a place to put throwaway projects");
    TempDir::new_in(base).expect("a throwaway directory")
}

/// Run git and insist it worked.
fn run(at: &Path, args: &[&str]) -> String {
    let done = Command::new("git")
        .args(args)
        .current_dir(at)
        .output()
        .expect("git is on the path");
    assert!(
        done.status.success(),
        "git {:?} failed:\n{}",
        args,
        String::from_utf8_lossy(&done.stderr)
    );
    String::from_utf8_lossy(&done.stdout).trim().to_string()
}

/// Run git and let it fail — for seeding a merge conflict on purpose.
fn run_anyway(at: &Path, args: &[&str]) {
    let _ = Command::new("git").args(args).current_dir(at).output();
}

/// Pin down everything the user running the tests might have set globally,
/// so what these cases assert comes from the repository and not from them.
fn settle(at: &Path) {
    // Append once after init or clone, before the test uses this repository.
    let mut config = fs::OpenOptions::new().append(true).open(at.join(".git/config")).unwrap();
    config.write_all(b"
[user]
    name = Atelier Tester
    email = tester@atelier.test
[commit]
    gpgsign = false
[tag]
    gpgsign = false
[pull]
    rebase = false
[push]
    default = simple
    autoSetupRemote = false
[core]
    hooksPath = hooks-that-are-not-there
[advice]
    detachedHead = false
").unwrap();
}

/// A repository with nothing saved in it yet.
fn a_repo() -> TempDir {
    let dir = scratch();
    run(dir.path(), &["init", "-q", "-b", "main", "."]);
    settle(dir.path());
    dir
}

/// A bare repository standing in for the shared copy.
fn a_shared_copy() -> TempDir {
    let dir = scratch();
    run(dir.path(), &["init", "-q", "--bare", "-b", "main", "."]);
    dir
}

/// Write a file into the project.
fn put(at: &Path, name: &str, body: &str) {
    let file = at.join(name);
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent).expect("a folder for the file");
    }
    fs::write(file, body).expect("the file is written");
}

/// Save everything, under a message.
fn save_all(at: &Path, message: &str) -> String {
    run(at, &["add", "-A"]);
    run(at, &["commit", "-q", "-m", message]);
    run(at, &["rev-parse", "HEAD"])
}

/// The absolute path a route is handed.
fn here(dir: &TempDir) -> String {
    dir.path().display().to_string()
}

// ----------------------------------------------------------------------------
// Reading what a route answered
// ----------------------------------------------------------------------------

/// Unwrap a route's answer into a status and a body, whichever way it went.
async fn answered(answer: git::Answer) -> (StatusCode, Value) {
    let response = match answer {
        Ok(response) => response,
        Err(refusal) => refusal.into_response(),
    };
    let code = response.status();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("a body");
    let value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).expect("the body is JSON")
    };
    (code, value)
}

async fn status_of(dir: &TempDir) -> (StatusCode, Value) {
    // Asked the way a reader who pressed refresh asks: these tests change the
    // repository behind the app's back and read it straight afterwards.
    answered(git::status(GitQuery(git::StatusParams { path: here(dir), fresh: true })).await).await
}

async fn branches_of(dir: &TempDir) -> (StatusCode, Value) {
    answered(git::branches(GitQuery(git::PathParams { path: here(dir) })).await).await
}

async fn log_of(dir: &TempDir, limit: u32) -> (StatusCode, Value) {
    filtered_log(
        dir,
        git::LogParams {
            limit,
            ..Default::default()
        },
    )
    .await
}

/// The log with filters on it. The path and a sane limit are filled in here so
/// a case says only what it is about.
async fn filtered_log(dir: &TempDir, mut params: git::LogParams) -> (StatusCode, Value) {
    params.path = here(dir);
    // Asked the way a reader who pressed refresh asks, as the status is.
    params.fresh = true;
    if params.limit == 0 {
        params.limit = 50;
    }
    answered(git::log(GitQuery(params)).await).await
}

/// One commit, with its message and its patch.
async fn shown(dir: &TempDir, sha: &str) -> (StatusCode, Value) {
    answered(
        git::show(GitQuery(git::ShowParams {
            path: here(dir),
            sha: sha.to_string(),
        }))
        .await,
    )
    .await
}

async fn stage(dir: &TempDir, files: &[&str]) -> (StatusCode, Value) {
    answered(
        git::stage(GitJson(git::FilesRequest {
            path: here(dir),
            files: files.iter().map(|f| (*f).to_string()).collect(),
            all: false,
            staged: false,
        }))
        .await,
    )
    .await
}

async fn unstage(dir: &TempDir, files: &[&str]) -> (StatusCode, Value) {
    answered(
        git::unstage(GitJson(git::FilesRequest {
            path: here(dir),
            files: files.iter().map(|f| (*f).to_string()).collect(),
            all: false,
            staged: false,
        }))
        .await,
    )
    .await
}

/// The bulk form of the same two: everything, rather than the files named.
async fn stage_all(dir: &TempDir) -> (StatusCode, Value) {
    answered(
        git::stage(GitJson(git::FilesRequest {
            path: here(dir),
            files: vec![],
            all: true,
            staged: false,
        }))
        .await,
    )
    .await
}

async fn unstage_all(dir: &TempDir) -> (StatusCode, Value) {
    answered(
        git::unstage(GitJson(git::FilesRequest {
            path: here(dir),
            files: vec![],
            all: true,
            staged: false,
        }))
        .await,
    )
    .await
}

async fn discard(dir: &TempDir, files: &[&str]) -> (StatusCode, Value) {
    answered(
        git::discard(GitJson(git::FilesRequest {
            path: here(dir),
            files: files.iter().map(|f| (*f).to_string()).collect(),
            all: false,
            staged: false,
        }))
        .await,
    )
    .await
}

async fn discard_all(dir: &TempDir) -> (StatusCode, Value) {
    answered(
        git::discard(GitJson(git::FilesRequest {
            path: here(dir),
            files: vec![],
            all: true,
            staged: false,
        }))
        .await,
    )
    .await
}

async fn remove(dir: &TempDir, files: &[&str]) -> (StatusCode, Value) {
    answered(
        git::remove(GitJson(git::FilesRequest {
            path: here(dir),
            files: files.iter().map(|f| (*f).to_string()).collect(),
            all: false,
            staged: false,
        }))
        .await,
    )
    .await
}

/// What a file says on disk right now.
fn reads(at: &Path, name: &str) -> String {
    fs::read_to_string(at.join(name)).expect("the file is there to read")
}

async fn commit(dir: &TempDir, message: &str, amend: bool) -> (StatusCode, Value) {
    answered(
        git::commit(GitJson(git::CommitRequest {
            path: here(dir),
            message: message.to_string(),
            amend,
        }))
        .await,
    )
    .await
}

async fn push(dir: &TempDir, set_upstream: bool) -> (StatusCode, Value) {
    answered(
        git::push(GitJson(git::PushRequest {
            path: here(dir),
            set_upstream,
            passphrase: None,
        }))
        .await,
    )
    .await
}

/// One file out of one of the status groups.
fn entry<'a>(body: &'a Value, group: &str, path: &str) -> Option<&'a Value> {
    body[group]
        .as_array()?
        .iter()
        .find(|file| file["path"] == path)
}

/// Every path in one of the status groups.
fn named(body: &Value, group: &str) -> Vec<String> {
    body[group]
        .as_array()
        .map(|group| {
            group
                .iter()
                .filter_map(|file| file["path"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

// ============================================================================
// bw-8dp8.1 — what a project has changed, and two requests not colliding
// ============================================================================

#[tokio::test]
async fn the_status_route_sorts_a_modified_a_renamed_a_staged_and_an_untracked_file() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "one\n");
    put(at, "moved.txt", "the same bytes either side of the move\n");
    save_all(at, "seed");

    put(at, "kept.txt", "one\ntwo\n"); // changed, not picked
    run(at, &["mv", "moved.txt", "renamed.txt"]); // moved, picked
    put(at, "added.txt", "new\n");
    run(at, &["add", "added.txt"]); // new, picked
    put(at, "untracked.txt", "loose\n"); // new, git has never heard of it

    let (code, body) = status_of(&repo).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(body["branch"], "main");
    assert_eq!(body["detached"], false);
    assert!(body["upstream"].is_null(), "there is no shared copy yet");
    assert_eq!(body["ahead"], 0);
    assert_eq!(body["behind"], 0);

    let added = entry(&body, "staged", "added.txt").expect("the new file is picked");
    assert_eq!(added["status"], "added");
    assert!(added["origPath"].is_null());

    let renamed = entry(&body, "staged", "renamed.txt").expect("the moved file is picked");
    assert_eq!(renamed["status"], "renamed");
    assert_eq!(
        renamed["origPath"], "moved.txt",
        "a rename record spends two NUL-separated fields; the second is where it came from"
    );

    let changed = entry(&body, "unstaged", "kept.txt").expect("the changed file is not picked");
    assert_eq!(changed["status"], "modified");

    assert_eq!(named(&body, "untracked"), vec!["untracked.txt"]);
    assert!(body["conflicted"].as_array().expect("a group").is_empty());

    // Each of the four lands in one group and no other.
    assert!(!named(&body, "unstaged").contains(&"added.txt".to_string()));
    assert!(!named(&body, "untracked").contains(&"added.txt".to_string()));
    assert!(!named(&body, "staged").contains(&"kept.txt".to_string()));
    assert!(!named(&body, "untracked").contains(&"kept.txt".to_string()));
    assert!(!named(&body, "untracked").contains(&"moved.txt".to_string()));
    assert!(!named(&body, "staged").contains(&"untracked.txt".to_string()));
}

#[tokio::test]
async fn every_file_under_an_untracked_folder_is_named() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "one\n");
    save_all(at, "seed");
    put(at, "fresh/deep/inside.txt", "hidden away\n");

    let (code, body) = status_of(&repo).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(
        named(&body, "untracked"),
        vec!["fresh/deep/inside.txt"],
        "--untracked-files=all names the file, not the folder"
    );
}

#[tokio::test]
async fn a_file_two_lines_of_work_disagree_about_lands_in_its_own_group() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "argued.txt", "how it started\n");
    save_all(at, "seed");

    run(at, &["branch", "other"]);
    put(at, "argued.txt", "what main thinks\n");
    save_all(at, "main's answer");
    run(at, &["switch", "-q", "other"]);
    put(at, "argued.txt", "what the other line thinks\n");
    save_all(at, "the other answer");
    run(at, &["switch", "-q", "main"]);
    run_anyway(at, &["merge", "other"]); // leaves a conflict on purpose

    let (code, body) = status_of(&repo).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(named(&body, "conflicted"), vec!["argued.txt"]);
    assert!(!named(&body, "staged").contains(&"argued.txt".to_string()));
    assert!(!named(&body, "unstaged").contains(&"argued.txt".to_string()));
}

#[tokio::test]
async fn a_detached_head_says_so_and_names_the_commit() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "one\n");
    let first = save_all(at, "first");
    put(at, "kept.txt", "one\ntwo\n");
    save_all(at, "second");
    run(at, &["switch", "-q", "--detach", &first]);

    let (code, body) = status_of(&repo).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(body["detached"], true);
    let named_as = body["branch"].as_str().expect("a name for the commit");
    assert!(
        first.starts_with(named_as) && !named_as.is_empty(),
        "a detached HEAD is named by its commit, got {named_as} for {first}"
    );

    let (code, listed) = branches_of(&repo).await;
    assert_eq!(code, StatusCode::OK);
    let current = listed["current"].as_str().expect("something is current");
    assert!(first.starts_with(current), "{current} is not part of {first}");
}

#[tokio::test]
async fn a_path_outside_the_home_directory_is_refused_before_git_is_run() {
    if cfg!(windows) {
        return;
    }
    let (code, body) = answered(
        git::status(GitQuery(git::StatusParams {
            path: "/etc".to_string(),
            fresh: true,
        }))
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::FORBIDDEN);
    let said = body["error"].as_str().expect("a reason");
    assert!(said.contains("denied"), "{said}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_mutating_calls_at_one_project_wait_for_each_other_instead_of_colliding() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "seed.txt", "seed\n");
    save_all(at, "seed");

    let names: Vec<String> = (0..12).map(|n| format!("file-{n}.txt")).collect();
    for name in &names {
        put(at, name, "something to pick\n");
    }

    // All at once at the same repository. Without a lock of our own, git's
    // index.lock lets one of these win and kills the rest.
    let calls = names.iter().map(|name| {
        git::stage(GitJson(git::FilesRequest {
            path: here(&repo),
            files: vec![name.clone()],
            all: false,
            staged: false,
        }))
    });
    let answers = futures::future::join_all(calls).await;

    for answer in answers {
        let (code, body) = answered(answer).await;
        assert_eq!(code, StatusCode::OK, "a concurrent pick was refused: {body}");
    }

    let (_, body) = status_of(&repo).await;
    let picked = named(&body, "staged");
    for name in &names {
        assert!(picked.contains(name), "{name} never made it into the index");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_project_queues_while_another_carries_on() {
    let waiting = a_repo();
    let free = a_repo();
    put(free.path(), "kept.txt", "one\n");

    let turn = git::repo_lock(waiting.path());
    let guard = turn.lock().await;

    // The same project, spelled another way, finds the very same lock.
    let same = git::repo_lock(&waiting.path().join("."));
    assert!(
        same.try_lock().is_err(),
        "one project must have one lock, however its path is spelled"
    );

    // A different project is not made to wait behind it.
    let elsewhere = tokio::time::timeout(Duration::from_secs(30), stage(&free, &["kept.txt"]))
        .await
        .expect("a pick in another project must not wait on this one");
    assert_eq!(elsewhere.0, StatusCode::OK);

    drop(guard);
}

// ============================================================================
// bw-8dp8.2 — picking, putting back, and saving
// ============================================================================

#[tokio::test]
async fn a_change_is_picked_put_back_picked_again_and_saved_under_the_typed_message() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "one\n");
    save_all(at, "seed");
    put(at, "kept.txt", "one\ntwo\n");

    let (code, _) = stage(&repo, &["kept.txt"]).await;
    assert_eq!(code, StatusCode::OK);
    let (_, body) = status_of(&repo).await;
    assert_eq!(
        entry(&body, "staged", "kept.txt").expect("picked")["status"],
        "modified"
    );
    assert!(entry(&body, "unstaged", "kept.txt").is_none());

    let (code, _) = unstage(&repo, &["kept.txt"]).await;
    assert_eq!(code, StatusCode::OK);
    let (_, body) = status_of(&repo).await;
    assert!(entry(&body, "staged", "kept.txt").is_none(), "put back");
    assert_eq!(
        entry(&body, "unstaged", "kept.txt").expect("still changed")["status"],
        "modified"
    );

    let (code, _) = stage(&repo, &["kept.txt"]).await;
    assert_eq!(code, StatusCode::OK);

    let typed = "Say what changed, in the words the user typed";
    let (code, saved) = commit(&repo, typed, false).await;
    assert_eq!(code, StatusCode::OK, "{saved}");
    let sha = saved["sha"].as_str().expect("a commit name");
    assert_eq!(sha, run(at, &["rev-parse", "HEAD"]));

    let last = run(at, &["log", "-1", "--format=%s%n%an%n%ae%n%cn%n%ce"]);
    let mut lines = last.lines();
    assert_eq!(lines.next(), Some(typed));
    assert_eq!(lines.next(), Some("Atelier Tester"));
    assert_eq!(lines.next(), Some("tester@atelier.test"));
    assert_eq!(
        lines.next(),
        Some("Atelier Tester"),
        "the committer is the identity the repository's own config carries"
    );
    assert_eq!(lines.next(), Some("tester@atelier.test"));

    let (_, body) = status_of(&repo).await;
    assert!(body["staged"].as_array().expect("a group").is_empty());
    assert!(body["unstaged"].as_array().expect("a group").is_empty());
}

#[tokio::test]
async fn saving_nothing_arrives_in_gits_own_words_and_an_amend_rewrites_the_last_one() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "one\n");
    save_all(at, "seed");

    let (code, refused) = commit(&repo, "nothing was picked", false).await;
    assert!(!code.is_success(), "an empty save must not report success");
    let said = refused["error"].as_str().expect("git's own words");
    assert!(said.contains("nothing to commit"), "{said}");

    put(at, "kept.txt", "one\ntwo\n");
    stage(&repo, &["kept.txt"]).await;
    let (code, _) = commit(&repo, "first wording", false).await;
    assert_eq!(code, StatusCode::OK);
    let before = run(at, &["rev-list", "--count", "HEAD"]);

    let (code, amended) = commit(&repo, "second wording", true).await;
    assert_eq!(code, StatusCode::OK, "{amended}");
    assert_eq!(run(at, &["log", "-1", "--format=%s"]), "second wording");
    assert_eq!(
        run(at, &["rev-list", "--count", "HEAD"]),
        before,
        "an amend rewrites the last save rather than adding one"
    );
}

#[tokio::test]
async fn picking_nothing_at_all_is_refused_rather_than_quietly_doing_nothing() {
    let repo = a_repo();
    put(repo.path(), "kept.txt", "one\n");
    save_all(repo.path(), "seed");

    let (code, body) = stage(&repo, &[]).await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().expect("a reason").contains("No files"));
}

#[tokio::test]
async fn picking_a_file_that_is_not_there_arrives_in_gits_own_words() {
    let repo = a_repo();
    put(repo.path(), "kept.txt", "one\n");
    save_all(repo.path(), "seed");

    let (code, body) = stage(&repo, &["never-written.txt"]).await;
    assert!(!code.is_success());
    let said = body["error"].as_str().expect("git's own words");
    assert!(said.contains("never-written.txt"), "{said}");
    assert!(said.contains("did not match any files"), "{said}");
}

// ============================================================================
// bw-8nwh.3 — the bulk and destructive actions
// ============================================================================

#[tokio::test]
async fn everything_is_picked_up_at_once_and_put_back_at_once() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "one\n");
    save_all(at, "seed");

    put(at, "kept.txt", "one\ntwo\n");
    put(at, "src/new.ts", "export const made = true;\n");
    fs::remove_file(at.join("kept.txt")).ok();
    put(at, "kept.txt", "one\ntwo\n");

    let (code, body) = stage_all(&repo).await;
    assert_eq!(code, StatusCode::OK, "{body}");

    // `git add -A`, so the file git had never heard of is picked up too — the
    // thing per-file staging would have needed two calls for.
    let (_, seen) = status_of(&repo).await;
    let mut picked = named(&seen, "staged");
    picked.sort();
    assert_eq!(picked, vec!["kept.txt", "src/new.ts"]);
    assert!(named(&seen, "untracked").is_empty(), "{seen}");

    let (code, body) = unstage_all(&repo).await;
    assert_eq!(code, StatusCode::OK, "{body}");

    let (_, seen) = status_of(&repo).await;
    assert!(named(&seen, "staged").is_empty(), "nothing is picked now: {seen}");
    // Putting the index back never touches what the files say on disk.
    assert_eq!(named(&seen, "unstaged"), vec!["kept.txt"]);
    assert_eq!(named(&seen, "untracked"), vec!["src/new.ts"]);
    assert_eq!(reads(at, "kept.txt"), "one\ntwo\n");
}

#[tokio::test]
async fn a_project_with_nothing_saved_yet_can_still_put_everything_back() {
    // `git restore --staged` needs a HEAD to read and dies without one, which
    // is exactly the repository somebody is most likely to be picking files in
    // and out of. `git reset` is why this passes.
    let repo = a_repo();
    put(repo.path(), "first.txt", "the very first file\n");

    let (code, body) = stage_all(&repo).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(named(&status_of(&repo).await.1, "staged"), vec!["first.txt"]);

    let (code, body) = unstage_all(&repo).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let (_, seen) = status_of(&repo).await;
    assert!(named(&seen, "staged").is_empty(), "{seen}");
    assert_eq!(named(&seen, "untracked"), vec!["first.txt"]);
}

#[tokio::test]
async fn discarding_one_file_puts_it_back_to_what_was_saved_and_leaves_the_others() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "spoilt.txt", "the words that were saved\n");
    put(at, "other.txt", "left alone\n");
    save_all(at, "seed");

    put(at, "spoilt.txt", "what an agent wrote over them\n");
    put(at, "other.txt", "left alone, and changed\n");

    let (code, body) = discard(&repo, &["spoilt.txt"]).await;
    assert_eq!(code, StatusCode::OK, "{body}");

    // The crux: the file on disk holds what HEAD holds again.
    assert_eq!(reads(at, "spoilt.txt"), "the words that were saved\n");
    // And nothing else was touched, which is the other half of doing what was
    // asked and no more.
    assert_eq!(reads(at, "other.txt"), "left alone, and changed\n");
    assert_eq!(named(&status_of(&repo).await.1, "unstaged"), vec!["other.txt"]);
}

#[tokio::test]
async fn discarding_a_files_unstaged_half_leaves_what_was_already_picked() {
    // A file changed, picked up, and then changed again is in both groups at
    // once. Discarding the row in "Not staged" has to lose only that half:
    // `restore --worktree` alone, never `--staged` with it.
    let repo = a_repo();
    let at = repo.path();
    put(at, "twice.txt", "one\n");
    save_all(at, "seed");

    put(at, "twice.txt", "one\ntwo\n");
    stage(&repo, &["twice.txt"]).await;
    put(at, "twice.txt", "one\ntwo\nthree\n");

    let (code, body) = discard(&repo, &["twice.txt"]).await;
    assert_eq!(code, StatusCode::OK, "{body}");

    assert_eq!(reads(at, "twice.txt"), "one\ntwo\n", "back to what was picked");
    let (_, seen) = status_of(&repo).await;
    assert_eq!(named(&seen, "staged"), vec!["twice.txt"], "{seen}");
    assert!(named(&seen, "unstaged").is_empty(), "{seen}");
}

#[tokio::test]
async fn a_file_git_has_never_heard_of_is_deleted_and_a_tracked_one_is_not() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "saved and staying\n");
    save_all(at, "seed");
    put(at, "scratch/notes.txt", "nobody told git about this\n");

    let (code, body) = remove(&repo, &["scratch/notes.txt"]).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert!(!at.join("scratch/notes.txt").exists(), "the file is still there");

    // `git clean` only ever touches untracked files, so a tracked path sent
    // here by mistake is left where it is rather than deleted.
    let (code, body) = remove(&repo, &["kept.txt"]).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(reads(at, "kept.txt"), "saved and staying\n");

    // And naming nothing is refused rather than sweeping the project.
    let (code, body) = remove(&repo, &[]).await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().expect("a reason").contains("No files"));
}

#[tokio::test]
async fn discarding_everything_clears_all_three_groups_and_keeps_what_is_ignored() {
    let repo = a_repo();
    let at = repo.path();
    put(at, ".gitignore", "*.log\nbuild/\n");
    put(at, "kept.txt", "the words that were saved\n");
    save_all(at, "seed");

    // One of each: changed and not picked, changed and picked, new, in a
    // new folder, and two the project has told git to look away from.
    put(at, "kept.txt", "changed by an agent\n");
    put(at, "picked.txt", "picked up but never saved\n");
    stage(&repo, &["picked.txt"]).await;
    put(at, "loose.txt", "nobody told git about this\n");
    put(at, "scratch/deeper.txt", "nor this\n");
    put(at, "noisy.log", "an ignored file\n");
    put(at, "build/output.bin", "an ignored build\n");

    let (code, body) = discard_all(&repo).await;
    assert_eq!(code, StatusCode::OK, "{body}");

    // Everything tracked is back at HEAD, and everything new has been removed.
    assert_eq!(reads(at, "kept.txt"), "the words that were saved\n");
    assert!(!at.join("picked.txt").exists(), "a picked-up new file survived");
    assert!(!at.join("loose.txt").exists(), "an untracked file survived");
    assert!(!at.join("scratch").exists(), "an untracked folder survived");

    // And what the project ignores is untouched. This is the whole reason the
    // route runs `git clean -fd` and never `-fdx`: `-x` is what deletes
    // somebody's .env, their node_modules and their build.
    assert_eq!(reads(at, "noisy.log"), "an ignored file\n");
    assert_eq!(reads(at, "build/output.bin"), "an ignored build\n");

    // git's own opinion, which is the only one that counts.
    assert_eq!(run(at, &["status", "--porcelain", "--untracked-files=all"]), "");
    let (_, seen) = status_of(&repo).await;
    assert!(named(&seen, "staged").is_empty(), "{seen}");
    assert!(named(&seen, "unstaged").is_empty(), "{seen}");
    assert!(named(&seen, "untracked").is_empty(), "{seen}");
}

#[tokio::test]
async fn discarding_nothing_at_all_is_refused_rather_than_quietly_doing_nothing() {
    let repo = a_repo();
    put(repo.path(), "kept.txt", "one\n");
    save_all(repo.path(), "seed");

    let (code, body) = discard(&repo, &[]).await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().expect("a reason").contains("No files"));
}

// ============================================================================
// bw-8dp8.3 — the shared copy
// ============================================================================

#[tokio::test]
async fn a_saved_change_reaches_a_bare_shared_copy_and_a_refusal_arrives_in_gits_own_words() {
    let shared = a_shared_copy();
    let shared_at = shared.path().display().to_string();

    let mine = a_repo();
    put(mine.path(), "kept.txt", "one\n");
    let first = save_all(mine.path(), "first");
    run(mine.path(), &["remote", "add", "origin", &shared_at]);

    let (code, sent) = push(&mine, true).await;
    assert_eq!(code, StatusCode::OK, "{sent}");
    assert_eq!(sent["ok"], true);
    assert!(
        !sent["output"].as_str().expect("what git printed").is_empty(),
        "git says something when it sends"
    );
    assert_eq!(
        run(shared.path(), &["rev-parse", "main"]),
        first,
        "the shared copy received the commit"
    );
    assert_eq!(
        run(mine.path(), &["rev-parse", "--abbrev-ref", "HEAD@{upstream}"]),
        "origin/main",
        "setUpstream leaves the branch following the shared copy"
    );

    // Somebody else's copy, taken before the next change landed.
    let theirs = scratch();
    run(theirs.path(), &["clone", "-q", &shared_at, "."]);
    settle(theirs.path());

    // The shared copy moves on without them.
    put(mine.path(), "kept.txt", "one\ntwo\n");
    let second = save_all(mine.path(), "second");
    let (code, sent) = push(&mine, false).await;
    assert_eq!(code, StatusCode::OK, "{sent}");

    // They try to send their own on top of a copy they no longer have.
    put(theirs.path(), "kept.txt", "one\nsomething else\n");
    save_all(theirs.path(), "theirs");
    let (code, refused) = push(&theirs, false).await;

    assert!(!code.is_success(), "a rejected push must not report success");
    let said = refused["error"].as_str().expect("git's own words");
    assert!(said.contains("[rejected]"), "not git's own words: {said}");
    assert!(
        said.contains("Updates were rejected"),
        "not git's own words: {said}"
    );
    assert!(
        said.contains("fetch first") || said.contains("non-fast-forward"),
        "git's reason was rewritten away: {said}"
    );
    assert_eq!(
        run(shared.path(), &["rev-parse", "main"]),
        second,
        "the shared copy kept what it had"
    );
}

#[tokio::test]
async fn fetch_counts_the_gap_and_pull_closes_it() {
    let shared = a_shared_copy();
    let shared_at = shared.path().display().to_string();

    let mine = a_repo();
    put(mine.path(), "kept.txt", "one\n");
    save_all(mine.path(), "first");
    run(mine.path(), &["remote", "add", "origin", &shared_at]);
    push(&mine, true).await;

    let theirs = scratch();
    run(theirs.path(), &["clone", "-q", &shared_at, "."]);
    settle(theirs.path());

    put(mine.path(), "kept.txt", "one\ntwo\n");
    let second = save_all(mine.path(), "second");
    let (code, _) = push(&mine, false).await;
    assert_eq!(code, StatusCode::OK);

    let (code, gap) = answered(
        git::fetch(GitJson(git::PathRequest {
            path: here(&theirs),
            passphrase: None,
        }))
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{gap}");
    assert_eq!(gap["ahead"], 0);
    assert_eq!(gap["behind"], 1);

    let (_, body) = status_of(&theirs).await;
    assert_eq!(body["upstream"], "origin/main");
    assert_eq!(body["behind"], 1);
    assert_eq!(body["ahead"], 0);

    let (code, pulled) = answered(
        git::pull(GitJson(git::PathRequest {
            path: here(&theirs),
            passphrase: None,
        }))
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{pulled}");
    assert_eq!(pulled["ok"], true);
    assert!(!pulled["output"]
        .as_str()
        .expect("what git printed")
        .is_empty());
    assert_eq!(
        run(theirs.path(), &["rev-parse", "HEAD"]),
        second,
        "the change came in"
    );
}

#[tokio::test]
async fn sending_with_no_shared_copy_at_all_arrives_in_gits_own_words() {
    let repo = a_repo();
    put(repo.path(), "kept.txt", "one\n");
    save_all(repo.path(), "first");

    let (code, refused) = push(&repo, false).await;
    assert!(!code.is_success());
    let said = refused["error"].as_str().expect("git's own words");
    assert!(
        said.contains("origin") || said.contains("No configured push destination"),
        "{said}"
    );
}

// ============================================================================
// bw-8dp8.4 — lines of work, switching between them, and saved changes
// ============================================================================

#[tokio::test]
async fn the_lines_of_work_are_listed_switched_and_their_saved_changes_read() {
    let shared = a_shared_copy();
    let repo = a_repo();
    let at = repo.path();

    put(at, "kept.txt", "one\n");
    save_all(at, "first");
    put(at, "kept.txt", "one\ntwo\n");
    save_all(at, "second");
    put(at, "kept.txt", "one\ntwo\nthree\n");
    save_all(at, "third");

    run(
        at,
        &["remote", "add", "origin", &shared.path().display().to_string()],
    );
    let (code, _) = push(&repo, true).await;
    assert_eq!(code, StatusCode::OK);

    // One more that the shared copy has not been told about.
    put(at, "kept.txt", "one\ntwo\nthree\nfour\n");
    save_all(at, "fourth");

    run(at, &["branch", "feature-one"]);
    run(at, &["branch", "feature-two"]);

    let (code, listed) = branches_of(&repo).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(listed["current"], "main");
    let all = listed["branches"].as_array().expect("a list");
    let names: Vec<&str> = all
        .iter()
        .map(|b| b["name"].as_str().expect("a name"))
        .collect();
    assert!(names.contains(&"main"), "{names:?}");
    assert!(names.contains(&"feature-one"), "{names:?}");
    assert!(names.contains(&"feature-two"), "{names:?}");
    assert!(names.contains(&"origin/main"), "{names:?}");

    let on_main = all.iter().find(|b| b["name"] == "main").expect("main");
    assert_eq!(on_main["upstream"], "origin/main");
    assert_eq!(on_main["ahead"], 1, "one save the shared copy has not got");
    assert_eq!(on_main["behind"], 0);
    assert_eq!(on_main["isRemote"], false);

    let shared_main = all
        .iter()
        .find(|b| b["name"] == "origin/main")
        .expect("the shared copy's branch");
    assert_eq!(shared_main["isRemote"], true);
    assert!(shared_main["upstream"].is_null());

    let untouched = all.iter().find(|b| b["name"] == "feature-one").expect("it");
    assert!(untouched["upstream"].is_null());
    assert_eq!(untouched["ahead"], 0);

    // Switching to another line of work moves HEAD.
    let (code, _) = answered(
        git::checkout(GitJson(git::CheckoutRequest {
            path: here(&repo),
            branch: "feature-one".to_string(),
            create: false,
            track: false,
        }))
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(run(at, &["rev-parse", "--abbrev-ref", "HEAD"]), "feature-one");
    let (_, listed) = branches_of(&repo).await;
    assert_eq!(listed["current"], "feature-one");

    // Starting one moves HEAD onto it too.
    let (code, _) = answered(
        git::checkout(GitJson(git::CheckoutRequest {
            path: here(&repo),
            branch: "feature-three".to_string(),
            create: true,
            track: false,
        }))
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(
        run(at, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "feature-three"
    );

    // A line of work that is not there is refused in git's own words.
    let (code, refused) = answered(
        git::checkout(GitJson(git::CheckoutRequest {
            path: here(&repo),
            branch: "no-such-line".to_string(),
            create: false,
            track: false,
        }))
        .await,
    )
    .await;
    assert!(!code.is_success());
    assert!(refused["error"]
        .as_str()
        .expect("git's own words")
        .contains("no-such-line"));

    // And the saved changes read back, newest first.
    let (code, history) = log_of(&repo, 50).await;
    assert_eq!(code, StatusCode::OK);
    let commits = history["commits"].as_array().expect("a list");
    assert_eq!(commits.len(), 4);
    let subjects: Vec<&str> = commits
        .iter()
        .map(|c| c["subject"].as_str().expect("a subject"))
        .collect();
    assert_eq!(subjects, vec!["fourth", "third", "second", "first"]);

    for saved in commits {
        assert_eq!(saved["author"], "Atelier Tester");
        assert_eq!(saved["email"], "tester@atelier.test");
        let when = saved["date"].as_str().expect("a time");
        assert!(
            DateTime::parse_from_rfc3339(when).is_ok(),
            "{when} is not an ISO 8601 timestamp"
        );
        let sha = saved["sha"].as_str().expect("a commit name");
        let short = saved["shortSha"].as_str().expect("a short commit name");
        assert_eq!(sha.len(), 40);
        assert!(!short.is_empty() && sha.starts_with(short));
    }

    let (_, only_two) = log_of(&repo, 2).await;
    assert_eq!(only_two["commits"].as_array().expect("a list").len(), 2);
}

#[tokio::test]
async fn a_message_with_more_than_one_line_reads_back_as_its_first_line() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "one\n");
    run(at, &["add", "-A"]);
    run(
        at,
        &[
            "commit",
            "-q",
            "-m",
            "What it does",
            "-m",
            "Why it does it, at length, over a second paragraph.",
        ],
    );

    let (code, history) = log_of(&repo, 50).await;
    assert_eq!(code, StatusCode::OK);
    let commits = history["commits"].as_array().expect("a list");
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0]["subject"], "What it does");
}

#[tokio::test]
async fn a_project_with_nothing_saved_yet_has_an_empty_history_and_still_answers() {
    let repo = a_repo();

    let (code, history) = log_of(&repo, 50).await;
    assert_eq!(code, StatusCode::OK);
    assert!(history["commits"].as_array().expect("a list").is_empty());

    let (code, body) = status_of(&repo).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(body["branch"], "main");
    assert_eq!(body["detached"], false);

    let (code, listed) = branches_of(&repo).await;
    assert_eq!(code, StatusCode::OK);
    assert!(listed["branches"].as_array().expect("a list").is_empty());
}

// ============================================================================
// Searching the history, and opening one commit
// ============================================================================

/// Subjects, in the order the log gave them.
fn subjects(history: &Value) -> Vec<String> {
    history["commits"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|c| c["subject"].as_str().expect("a subject").to_string())
        .collect()
}

/// Paths, in the order the patch gave them.
fn paths(files: &Value) -> Vec<String> {
    files
        .as_array()
        .expect("a list")
        .iter()
        .map(|f| f["path"].as_str().expect("a path").to_string())
        .collect()
}

/// Commit as somebody else, so an author search has two names to choose
/// between.
fn save_as(at: &Path, message: &str, who: &str, email: &str) -> String {
    run(at, &["add", "-A"]);
    run(
        at,
        &[
            "-c",
            &format!("user.name={who}"),
            "-c",
            &format!("user.email={email}"),
            "commit",
            "-q",
            "-m",
            message,
        ],
    );
    run(at, &["rev-parse", "HEAD"])
}

/// A history with two authors, two folders and four messages in it.
fn a_history() -> TempDir {
    let repo = a_repo();
    let at = repo.path();
    put(at, "src/one.ts", "one\n");
    save_all(at, "first: the beginning");
    put(at, "src/two.ts", "two\n");
    save_as(
        at,
        "second: a fix for toasts",
        "Someone Else",
        "else@atelier.test",
    );
    put(at, "docs/note.md", "note\n");
    save_all(at, "third: docs only");
    put(at, "src/one.ts", "one\nmore\n");
    save_all(at, "fourth: the end");
    repo
}

#[tokio::test]
async fn words_typed_into_the_search_narrow_the_log_to_the_commits_that_hold_them() {
    let repo = a_history();

    let (code, found) = filtered_log(
        &repo,
        git::LogParams {
            grep: Some("toasts".to_string()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(subjects(&found), vec!["second: a fix for toasts"]);

    // Case is not something a person searching their own history should have to
    // get right.
    let (_, shouting) = filtered_log(
        &repo,
        git::LogParams {
            grep: Some("TOASTS".to_string()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(subjects(&shouting), vec!["second: a fix for toasts"]);

    // A search that matches nothing is an empty list, not a failure.
    let (code, none) = filtered_log(
        &repo,
        git::LogParams {
            grep: Some("nothing here says this".to_string()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert!(none["commits"].as_array().expect("a list").is_empty());
}

#[tokio::test]
async fn a_search_holding_characters_a_pattern_would_choke_on_is_read_as_plain_words() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "one.ts", "one\n");
    save_all(at, "guard paint(text) against an empty line");
    put(at, "two.ts", "two\n");
    save_all(at, "unrelated");

    // Unescaped brackets are a bad regular expression, and a person typing the
    // name of a function has not written one.
    let (code, found) = filtered_log(
        &repo,
        git::LogParams {
            grep: Some("paint(text)".to_string()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(
        subjects(&found),
        vec!["guard paint(text) against an empty line"]
    );
}

#[tokio::test]
async fn the_log_can_be_narrowed_by_who_wrote_it_by_when_and_by_what_it_touched() {
    let repo = a_history();

    let (_, theirs) = filtered_log(
        &repo,
        git::LogParams {
            author: Some("someone else".to_string()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(subjects(&theirs), vec!["second: a fix for toasts"]);

    let (_, touched) = filtered_log(
        &repo,
        git::LogParams {
            file: Some("docs".to_string()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(subjects(&touched), vec!["third: docs only"]);

    // Everything in this repository was saved a moment ago, so a window that
    // closed an hour ago holds none of it and one that opened an hour ago
    // holds all of it.
    let (_, older) = filtered_log(
        &repo,
        git::LogParams {
            until: Some("1 hour ago".to_string()),
            ..Default::default()
        },
    )
    .await;
    assert!(older["commits"].as_array().expect("a list").is_empty());

    let (_, recent) = filtered_log(
        &repo,
        git::LogParams {
            since: Some("1 hour ago".to_string()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(recent["commits"].as_array().expect("a list").len(), 4);
}

#[tokio::test]
async fn the_log_can_be_walked_further_back_than_one_read() {
    let repo = a_history();

    let (_, first_two) = filtered_log(
        &repo,
        git::LogParams {
            limit: 2,
            ..Default::default()
        },
    )
    .await;
    assert_eq!(
        subjects(&first_two),
        vec!["fourth: the end", "third: docs only"]
    );

    let (_, next_two) = filtered_log(
        &repo,
        git::LogParams {
            limit: 2,
            skip: 2,
            ..Default::default()
        },
    )
    .await;
    assert_eq!(
        subjects(&next_two),
        vec!["second: a fix for toasts", "first: the beginning"]
    );
}

#[tokio::test]
async fn a_commit_name_finds_its_commit_even_when_the_words_beside_it_do_not() {
    let repo = a_history();
    let at = repo.path();
    let wanted = run(at, &["rev-parse", "HEAD~3"]);
    let prefix = &wanted[..8];

    // The words are the name itself, which no message holds: without the name
    // being looked up in its own right the answer would be empty, and a person
    // who pasted a commit's name would be told it is not there.
    let (code, found) = filtered_log(
        &repo,
        git::LogParams {
            grep: Some(prefix.to_string()),
            sha: Some(prefix.to_string()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(subjects(&found), vec!["first: the beginning"]);

    // Half a name that belongs to nothing is simply no extra answer. Typing
    // looks like this on the way to a name that does exist.
    let (code, none) = filtered_log(
        &repo,
        git::LogParams {
            grep: Some("ffffffff".to_string()),
            sha: Some("ffffffff".to_string()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert!(none["commits"].as_array().expect("a list").is_empty());
}

#[tokio::test]
async fn a_filter_that_would_read_as_a_switch_or_climb_out_of_the_project_is_refused() {
    let repo = a_history();

    for params in [
        git::LogParams {
            file: Some("../elsewhere".to_string()),
            ..Default::default()
        },
        git::LogParams {
            file: Some("/etc".to_string()),
            ..Default::default()
        },
        git::LogParams {
            reference: Some("--output=/tmp/taken".to_string()),
            ..Default::default()
        },
    ] {
        let (code, _) = filtered_log(&repo, params).await;
        assert_eq!(code, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn every_commit_in_the_log_says_what_it_was_built_on_and_what_points_at_it() {
    let repo = a_history();
    let at = repo.path();
    run(at, &["tag", "v1"]);

    let (code, history) = log_of(&repo, 50).await;
    assert_eq!(code, StatusCode::OK);
    let commits = history["commits"].as_array().expect("a list");

    let newest = &commits[0];
    let decorations: Vec<&str> = newest["refs"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|r| r.as_str().expect("a name"))
        .collect();
    assert!(
        decorations.iter().any(|r| r.contains("main")),
        "{decorations:?} does not name the branch"
    );
    assert!(
        decorations.contains(&"tag: v1"),
        "{decorations:?} does not name the tag"
    );

    let parents = newest["parents"].as_array().expect("a list");
    assert_eq!(parents.len(), 1);
    assert_eq!(parents[0], run(at, &["rev-parse", "HEAD~1"]));

    // The first commit of all was built on nothing.
    let oldest = commits.last().expect("a first commit");
    assert!(oldest["parents"].as_array().expect("a list").is_empty());
    assert!(oldest["refs"].as_array().expect("a list").is_empty());
}

#[tokio::test]
async fn one_commit_comes_back_with_its_whole_message_its_people_and_its_patch() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "one\n");
    save_all(at, "seed");
    put(at, "kept.txt", "one\ntwo\n");
    put(at, "added.txt", "new\n");
    run(at, &["add", "-A"]);
    run(
        at,
        &[
            "commit",
            "-q",
            "-m",
            "What it does",
            "-m",
            "Why it does it, over a second paragraph.",
        ],
    );
    let sha = run(at, &["rev-parse", "HEAD"]);

    let (code, body) = shown(&repo, &sha).await;
    assert_eq!(code, StatusCode::OK);
    let commit = &body["commit"];

    assert_eq!(commit["sha"], sha);
    assert_eq!(commit["subject"], "What it does");
    assert_eq!(
        commit["body"],
        "What it does\n\nWhy it does it, over a second paragraph."
    );
    assert_eq!(commit["author"], "Atelier Tester");
    assert_eq!(commit["committer"], "Atelier Tester");
    assert_eq!(commit["merge"], false);
    assert_eq!(commit["comparedWith"], run(at, &["rev-parse", "HEAD~1"]));
    assert!(
        DateTime::parse_from_rfc3339(commit["committerDate"].as_str().expect("a time")).is_ok()
    );

    assert_eq!(paths(&body["files"]), vec!["added.txt", "kept.txt"]);
    let changed = &body["files"][1];
    assert_eq!(changed["status"], "modified");
    assert_eq!(changed["additions"], 1);
    assert_eq!(changed["deletions"], 0);
    assert_eq!(body["files"][0]["status"], "added");

    // A prefix of the name opens the same commit, which is what a person
    // pastes out of the log.
    let (code, by_prefix) = shown(&repo, &sha[..8]).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(by_prefix["commit"]["sha"], sha);
}

#[tokio::test]
async fn the_first_commit_of_all_is_compared_with_nothing_and_reads_as_added() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "one.txt", "one\n");
    let sha = save_all(at, "the beginning");

    let (code, body) = shown(&repo, &sha).await;
    assert_eq!(code, StatusCode::OK);
    assert!(body["commit"]["comparedWith"].is_null());
    assert!(body["commit"]["parents"]
        .as_array()
        .expect("a list")
        .is_empty());
    assert_eq!(paths(&body["files"]), vec!["one.txt"]);
    assert_eq!(body["files"][0]["status"], "added");
}

#[tokio::test]
async fn a_merge_is_marked_as_one_and_shows_what_it_brought_in() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "base.txt", "base\n");
    save_all(at, "base");
    run(at, &["checkout", "-q", "-b", "side"]);
    put(at, "side.txt", "from the side\n");
    save_all(at, "work on the side");
    run(at, &["checkout", "-q", "main"]);
    put(at, "main.txt", "from the main line\n");
    save_all(at, "work on the main line");
    run(
        at,
        &["merge", "-q", "--no-ff", "-m", "bring the side in", "side"],
    );
    let sha = run(at, &["rev-parse", "HEAD"]);

    let (code, body) = shown(&repo, &sha).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(body["commit"]["merge"], true);
    assert_eq!(
        body["commit"]["parents"].as_array().expect("a list").len(),
        2
    );

    // `git show` prints nothing at all for a merge. Comparing it with its
    // first parent says what the merge actually brought onto this line, which
    // is the only answer a person clicking it is looking for (bw-g6zy.1).
    assert_eq!(paths(&body["files"]), vec!["side.txt"]);
}

#[tokio::test]
async fn a_commit_that_changed_an_image_says_so_and_carries_no_lines() {
    let repo = a_repo();
    let at = repo.path();
    fs::write(at.join("logo.png"), [0u8, 1, 2, 0, 3, 4, 0, 255]).expect("an image is written");
    let sha = save_all(at, "an image");

    let (code, body) = shown(&repo, &sha).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(paths(&body["files"]), vec!["logo.png"]);
    assert_eq!(body["files"][0]["binary"], true);
    assert!(body["files"][0]["hunks"]
        .as_array()
        .expect("a list")
        .is_empty());
}

#[tokio::test]
async fn a_commit_carried_over_from_somewhere_else_names_both_people() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "one.txt", "one\n");
    save_all(at, "base");
    run(at, &["checkout", "-q", "-b", "side"]);
    put(at, "two.txt", "two\n");
    save_as(at, "written elsewhere", "Someone Else", "else@atelier.test");
    let written = run(at, &["rev-parse", "HEAD"]);
    run(at, &["checkout", "-q", "main"]);
    run(at, &["cherry-pick", &written]);
    let carried = run(at, &["rev-parse", "HEAD"]);

    let (code, body) = shown(&repo, &carried).await;
    assert_eq!(code, StatusCode::OK);
    let commit = &body["commit"];
    assert_eq!(commit["author"], "Someone Else");
    assert_eq!(commit["email"], "else@atelier.test");
    assert_eq!(commit["committer"], "Atelier Tester");
    assert_eq!(commit["committerEmail"], "tester@atelier.test");
}

#[tokio::test]
async fn a_commit_this_project_does_not_have_is_a_plain_not_found() {
    let repo = a_history();

    let (code, _) = shown(&repo, "ffffffffffffffffffffffffffffffffffffffff").await;
    assert_eq!(code, StatusCode::NOT_FOUND);

    let (code, _) = shown(&repo, "   ").await;
    assert_eq!(code, StatusCode::BAD_REQUEST);

    let (code, _) = shown(&repo, "--output=/tmp/taken").await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
}

// ============================================================================
// The route contract itself — the URLs, the methods, and the JSON a browser
// would actually receive
// ============================================================================

/// Every route the contract names, as `app.rs` is expected to register it.
const CONTRACT: [(&str, &str); 17] = [
    ("get", "/api/git/status"),
    ("post", "/api/git/stage"),
    ("post", "/api/git/unstage"),
    // The two destructive ones the panel asks about first (bw-8nwh.3).
    ("post", "/api/git/discard"),
    ("post", "/api/git/remove"),
    ("post", "/api/git/commit"),
    ("post", "/api/git/fetch"),
    ("post", "/api/git/pull"),
    ("post", "/api/git/push"),
    ("get", "/api/git/branches"),
    ("post", "/api/git/checkout"),
    ("get", "/api/git/log"),
    // Every working-tree change against HEAD, which the chat draws in place
    // of its transcript (bw-rx1y.2).
    ("get", "/api/git/diff"),
    // One commit, its message and its patch, which the panel draws when a
    // commit in the log is chosen (bw-g6zy.1).
    ("get", "/api/git/show"),
    // A project's checkouts by name, which the place a chat works in is
    // chosen from (bw-ov7a.1).
    ("get", "/api/git/trees"),
    ("post", "/api/git/trees"),
    ("delete", "/api/git/trees"),
];

/// The eleventh route, older than the ten the contract names and answering a
/// shape of its own. A request it turns away before git is reached still has
/// to read exactly like one the ten turn away (bw-8dp8.11).
const OLDER: [(&str, &str); 1] = [("get", "/api/git/branch-status")];

#[test]
fn the_server_registers_every_route_the_contract_names() {
    let handlers = [
        "status", "stage", "unstage", "discard", "remove", "commit", "fetch", "pull", "push",
        "branches", "checkout", "log", "diff", "show", "trees", "new_tree", "drop_tree",
    ];
    let app = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("app.rs"),
    )
    .expect("the server's own wiring");

    for ((method, url), handler) in CONTRACT.iter().zip(handlers) {
        let wiring = format!("\"{url}\", {method}(routes::git::{handler})");
        assert!(
            app.contains(&wiring),
            "app.rs does not register {method} {url}"
        );
    }
}

/// Serve the git routes on a port the operating system picks, so the URLs, the
/// methods and the JSON keys are exercised over real HTTP rather than assumed.
async fn served() -> (String, tokio::task::JoinHandle<()>) {
    let app = axum::Router::new()
        .route("/api/git/status", axum::routing::get(git::status))
        .route("/api/git/stage", axum::routing::post(git::stage))
        .route("/api/git/unstage", axum::routing::post(git::unstage))
        .route("/api/git/discard", axum::routing::post(git::discard))
        .route("/api/git/remove", axum::routing::post(git::remove))
        .route("/api/git/commit", axum::routing::post(git::commit))
        .route("/api/git/fetch", axum::routing::post(git::fetch))
        .route("/api/git/pull", axum::routing::post(git::pull))
        .route("/api/git/push", axum::routing::post(git::push))
        .route("/api/git/branches", axum::routing::get(git::branches))
        .route("/api/git/checkout", axum::routing::post(git::checkout))
        .route("/api/git/log", axum::routing::get(git::log))
        .route("/api/git/diff", axum::routing::get(git::diff))
        .route("/api/git/show", axum::routing::get(git::show))
        .route("/api/git/trees", axum::routing::get(git::trees))
        .route("/api/git/trees", axum::routing::post(git::new_tree))
        .route("/api/git/trees", axum::routing::delete(git::drop_tree))
        .route(
            "/api/git/branch-status",
            axum::routing::get(git::branch_status),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a port of our own");
    let at = listener.local_addr().expect("the port we were given");
    let serving = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{at}"), serving)
}

#[tokio::test]
async fn the_routes_answer_over_http_in_the_shape_the_contract_promises() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "one\n");
    save_all(at, "seed");
    put(at, "kept.txt", "one\ntwo\n");
    put(at, "loose.txt", "loose\n");

    let (base, serving) = served().await;
    let web = reqwest::Client::new();
    let path = here(&repo);

    let body: Value = web
        .get(format!("{base}/api/git/status"))
        .query(&[("path", path.as_str())])
        .send()
        .await
        .expect("an answer")
        .json()
        .await
        .expect("JSON");
    assert_eq!(body["branch"], "main");
    assert!(body["upstream"].is_null());
    assert_eq!(
        entry(&body, "unstaged", "kept.txt").expect("the changed file")["status"],
        "modified"
    );
    assert_eq!(named(&body, "untracked"), vec!["loose.txt"]);

    let answer = web
        .post(format!("{base}/api/git/stage"))
        .json(&serde_json::json!({ "path": path, "files": ["kept.txt"] }))
        .send()
        .await
        .expect("an answer");
    assert_eq!(answer.status(), 200);

    let answer = web
        .post(format!("{base}/api/git/commit"))
        .json(&serde_json::json!({ "path": path, "message": "over the wire" }))
        .send()
        .await
        .expect("an answer");
    assert_eq!(answer.status(), 200);
    let saved: Value = answer.json().await.expect("JSON");
    assert_eq!(
        saved["sha"].as_str().expect("a commit name"),
        run(at, &["rev-parse", "HEAD"])
    );

    let history: Value = web
        .get(format!("{base}/api/git/log"))
        .query(&[("path", path.as_str()), ("limit", "1")])
        .send()
        .await
        .expect("an answer")
        .json()
        .await
        .expect("JSON");
    assert_eq!(history["commits"][0]["subject"], "over the wire");
    assert!(
        history["commits"][0]["shortSha"].is_string(),
        "the browser is promised shortSha, not short_sha"
    );

    let listed: Value = web
        .get(format!("{base}/api/git/branches"))
        .query(&[("path", path.as_str())])
        .send()
        .await
        .expect("an answer")
        .json()
        .await
        .expect("JSON");
    assert_eq!(listed["current"], "main");
    assert_eq!(listed["branches"][0]["isRemote"], false);

    // `setUpstream` is read from the body as the contract spells it, and the
    // failure that follows is git's own, word for word.
    let answer = web
        .post(format!("{base}/api/git/push"))
        .json(&serde_json::json!({ "path": path, "setUpstream": true }))
        .send()
        .await
        .expect("an answer");
    assert!(!answer.status().is_success());
    let refused: Value = answer.json().await.expect("JSON");
    let said = refused["error"].as_str().expect("git's own words");
    assert!(said.contains("origin"), "{said}");

    // A checkout of its own, made and then listed over the wire: the browser
    // is promised `isMain`, not `is_main`, and the same name it asked for
    // (bw-ov7a.1).
    let made: Value = web
        .post(format!("{base}/api/git/trees"))
        .json(&serde_json::json!({
            "path": path, "name": "over-the-wire", "branch": "wired", "create": true
        }))
        .send()
        .await
        .expect("an answer")
        .json()
        .await
        .expect("JSON");
    assert_eq!(made["name"], "over-the-wire", "{made}");
    assert_eq!(made["branch"], "wired");
    assert_eq!(made["isMain"], false);

    let checkouts: Value = web
        .get(format!("{base}/api/git/trees"))
        .query(&[("path", path.as_str())])
        .send()
        .await
        .expect("an answer")
        .json()
        .await
        .expect("JSON");
    assert_eq!(checkouts["trees"][0]["isMain"], true);
    assert_eq!(checkouts["trees"][1]["name"], "over-the-wire");
    assert!(
        checkouts["place"]
            .as_str()
            .expect("where a new one would go")
            .ends_with("worktrees"),
        "{checkouts}"
    );

    let answer = web
        .delete(format!("{base}/api/git/trees"))
        .json(&serde_json::json!({ "path": path, "name": "over-the-wire" }))
        .send()
        .await
        .expect("an answer");
    assert_eq!(answer.status(), 200);

    serving.abort();
}

// ============================================================================
// bw-8dp8.8 — a request turned away before it ever reaches git
// ============================================================================

/// What a refusal has to be, whichever side of the handler it came from: JSON,
/// carrying a reason, and not the bare status line.
///
/// The panel reads `error` out of the body and only falls back to the status
/// line when there is nothing there, so plain text from the framework showed
/// the user "Unprocessable Entity" and nothing about what was wrong.
async fn a_reason_in_json(answer: reqwest::Response, about: &str) -> String {
    let code = answer.status();
    assert!(!code.is_success(), "{about} was accepted");

    let kind = answer
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok())
        .unwrap_or("")
        .to_string();
    assert!(
        kind.starts_with("application/json"),
        "{about} answered {kind:?}, not JSON"
    );

    let raw = answer.text().await.expect("a body");
    let body: Value = serde_json::from_str(&raw)
        .unwrap_or_else(|_| panic!("{about} answered plain text, not JSON: {raw}"));
    let said = body["error"]
        .as_str()
        .unwrap_or_else(|| panic!("{about} answered JSON with no error in it: {raw}"))
        .to_string();

    assert!(!said.is_empty(), "{about} gave an empty reason");
    // The whole point: what reaches the user is the reason, not the bare
    // status line they were being shown instead of one.
    assert_ne!(
        said,
        code.canonical_reason().unwrap_or_default(),
        "{about} said nothing but its own status"
    );
    said
}

#[tokio::test]
async fn a_body_that_is_not_json_is_refused_in_the_same_shape_git_is() {
    let (base, serving) = served().await;
    let web = reqwest::Client::new();

    for (method, url) in CONTRACT.iter().filter(|(method, _)| *method == "post") {
        let answer = web
            .post(format!("{base}{url}"))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            // Cut off mid-way: what a half-sent body looks like.
            .body("{\"path\": ")
            .send()
            .await
            .expect("an answer");
        let said = a_reason_in_json(answer, &format!("{method} {url} with a broken body")).await;
        assert!(
            said.to_lowercase().contains("json"),
            "{url} did not say what was wrong with the body: {said}"
        );
    }

    serving.abort();
}

#[tokio::test]
async fn a_request_that_names_no_project_is_refused_in_the_same_shape_git_is() {
    let (base, serving) = served().await;
    let web = reqwest::Client::new();

    for (method, url) in CONTRACT.iter().chain(OLDER.iter()) {
        let answer = if *method == "post" {
            // Well-formed JSON, but without the one field every route needs.
            web.post(format!("{base}{url}"))
                .json(&serde_json::json!({}))
                .send()
                .await
        } else {
            // And the read routes' half of the same thing: no `?path=` at all.
            web.get(format!("{base}{url}")).send().await
        }
        .expect("an answer");

        let said = a_reason_in_json(answer, &format!("{method} {url} naming no project")).await;
        assert!(
            said.contains("path"),
            "{url} did not say which field was missing: {said}"
        );
    }

    serving.abort();
}

#[tokio::test]
async fn a_body_sent_as_something_other_than_json_is_refused_in_the_same_shape_git_is() {
    let (base, serving) = served().await;
    let web = reqwest::Client::new();

    let answer = web
        .post(format!("{base}/api/git/commit"))
        .header(reqwest::header::CONTENT_TYPE, "text/plain")
        .body("path=/somewhere&message=hello")
        .send()
        .await
        .expect("an answer");

    let said = a_reason_in_json(answer, "a body sent as text/plain").await;
    assert!(
        said.to_lowercase().contains("content-type"),
        "the reason did not name the content type: {said}"
    );

    serving.abort();
}

#[tokio::test]
async fn the_older_route_named_no_line_of_work_is_refused_in_the_same_shape_git_is() {
    let (base, serving) = served().await;
    let web = reqwest::Client::new();

    // branch-status is the one route that needs a second parameter, so it is
    // the one that can be turned away for a field none of the other ten have.
    let answer = web
        .get(format!("{base}/api/git/branch-status"))
        .query(&[("path", "/tmp")])
        .send()
        .await
        .expect("an answer");

    let said = a_reason_in_json(answer, "branch-status naming no line of work").await;
    assert!(
        said.contains("branch"),
        "branch-status did not say which field was missing: {said}"
    );

    serving.abort();
}

// ============================================================================
// bw-8dp8.12 — the older route, answering what the app already reads
// ============================================================================

/// Ask the older route about one line of work over real HTTP, exactly the way
/// `src/lib/api.ts` asks it — `?path=&branch=`, JSON back — and hand over the
/// body it answered with.
async fn branch_status_of(base: &str, dir: &TempDir, branch: &str) -> Value {
    let path = here(dir);
    let answer = reqwest::Client::new()
        .get(format!("{base}/api/git/branch-status"))
        .query(&[("path", path.as_str()), ("branch", branch)])
        .send()
        .await
        .expect("an answer");
    assert_eq!(answer.status(), 200, "branch-status turned {branch} away");
    let kind = answer
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok())
        .unwrap_or("")
        .to_string();
    assert!(
        kind.starts_with("application/json"),
        "branch-status answered {kind:?}, not JSON"
    );
    answer.json().await.expect("JSON")
}

#[tokio::test]
async fn the_older_route_counts_a_known_line_of_works_distance_and_sees_it_go_dirty() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "how it started\n");
    save_all(at, "seed");

    // Two changes saved on the line of work, one saved on main after it left.
    // Those two numbers are where the route's ahead and behind have to come
    // from, and this seeding is the only place they are written down.
    run(at, &["branch", "feature"]);
    run(at, &["switch", "-q", "feature"]);
    put(at, "first.txt", "one\n");
    save_all(at, "the first thing feature did");
    put(at, "second.txt", "two\n");
    save_all(at, "the second thing feature did");
    run(at, &["switch", "-q", "main"]);
    put(at, "elsewhere.txt", "main moved on\n");
    save_all(at, "what main did meanwhile");
    run(at, &["switch", "-q", "feature"]);

    let (base, serving) = served().await;

    let body = branch_status_of(&base, &repo, "feature").await;
    let mut keys: Vec<&str> = body
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["ahead", "behind", "dirty", "exists"],
        "these are the names the app reads out of the body"
    );
    assert_eq!(body["exists"], true);
    assert_eq!(body["ahead"], 2, "feature saved two changes main has not");
    assert_eq!(body["behind"], 1, "main saved one change feature has not");
    assert_eq!(body["dirty"], false, "everything is saved");

    // main is its own base, so it is neither ahead of nor behind itself.
    let body = branch_status_of(&base, &repo, "main").await;
    assert_eq!(body["exists"], true);
    assert_eq!(body["ahead"], 0);
    assert_eq!(body["behind"], 0);

    // The same line of work, the same distance, once a saved file is changed
    // and left unsaved.
    put(at, "kept.txt", "how it is going\n");
    let body = branch_status_of(&base, &repo, "feature").await;
    assert_eq!(body["dirty"], true, "kept.txt is changed and not saved");
    assert_eq!(body["exists"], true);
    assert_eq!(body["ahead"], 2, "changing a file moves nothing");
    assert_eq!(body["behind"], 1, "changing a file moves nothing");

    serving.abort();
}

#[tokio::test]
async fn the_older_route_says_a_line_of_work_that_is_not_there_is_not_there() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "one\n");
    save_all(at, "seed");
    put(at, "kept.txt", "one\ntwo\n");

    let (base, serving) = served().await;

    // The project really is changed — the line of work it is on says so.
    let known = branch_status_of(&base, &repo, "main").await;
    assert_eq!(known["exists"], true);
    assert_eq!(known["dirty"], true);

    // The one that is not there still answers 200, with everything at rest.
    // The app reads this body the same way it reads the one above, so a
    // missing line of work must not arrive looking like a changed project.
    let missing = branch_status_of(&base, &repo, "no-such-line-of-work").await;
    assert_eq!(missing["exists"], false);
    assert_eq!(missing["ahead"], 0);
    assert_eq!(missing["behind"], 0);
    assert_eq!(
        missing["dirty"], false,
        "the very same changed project reads clean once the line of work has been removed"
    );

    serving.abort();
}

#[tokio::test]
async fn a_project_whose_only_change_is_a_file_git_has_never_heard_of_reads_as_changed() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "one\n");
    save_all(at, "seed");

    let (base, serving) = served().await;

    let clean = branch_status_of(&base, &repo, "main").await;
    assert_eq!(clean["dirty"], false, "nothing has been touched yet");

    put(at, "loose.txt", "git has never heard of this\n");
    let after = branch_status_of(&base, &repo, "main").await;
    assert_eq!(
        after["dirty"], true,
        "git status --porcelain names an untracked file too, so the project is changed"
    );

    serving.abort();
}

// ----------------------------------------------------------------------------
// A project's checkouts, by name: GET/POST/DELETE /api/git/trees
// ----------------------------------------------------------------------------

async fn trees_of(dir: &TempDir) -> (StatusCode, Value) {
    answered(git::trees(GitQuery(git::PathParams { path: here(dir) })).await).await
}

async fn make_tree(
    dir: &TempDir,
    name: &str,
    branch: &str,
    create: bool,
    base: Option<&str>,
) -> (StatusCode, Value) {
    answered(
        git::new_tree(GitJson(git::NewTreeRequest {
            path: here(dir),
            name: name.to_string(),
            branch: branch.to_string(),
            create,
            base: base.map(str::to_string),
        }))
        .await,
    )
    .await
}

async fn drop_tree(dir: &TempDir, name: &str, force: bool) -> (StatusCode, Value) {
    answered(
        git::drop_tree(GitJson(git::DropTreeRequest {
            path: here(dir),
            name: name.to_string(),
            force,
        }))
        .await,
    )
    .await
}

/// The row for one checkout, by the name it is listed under.
fn tree_named<'a>(body: &'a Value, name: &str) -> &'a Value {
    body["trees"]
        .as_array()
        .expect("the checkouts are a list")
        .iter()
        .find(|tree| tree["name"] == name)
        .unwrap_or_else(|| panic!("no checkout called {name:?} in {body}"))
}

/// A project with one commit on `main`, ready to hang worktrees off.
fn a_project_with_history() -> TempDir {
    let repo = a_repo();
    put(repo.path(), "kept.txt", "one\n");
    save_all(repo.path(), "seed");
    repo
}

#[tokio::test]
async fn every_checkout_of_a_project_is_listed_by_its_own_name_and_branch() {
    let repo = a_project_with_history();
    let at = repo.path();
    run(at, &["branch", "reading"]);
    run(at, &["branch", "writing"]);
    let first = at.join("worktrees").join("one");
    let second = at.join("worktrees").join("two");
    run(at, &["worktree", "add", &first.display().to_string(), "reading"]);
    run(at, &["worktree", "add", &second.display().to_string(), "writing"]);

    // One of them is worked in, the other is not, and one of them has a commit
    // the project does not: the three things a row carries beyond its name.
    put(&first, "touched.txt", "unsaved\n");
    put(&second, "added.txt", "saved\n");
    save_all(&second, "work done in the second tree");

    let (code, body) = trees_of(&repo).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(body["trees"].as_array().expect("a list").len(), 3);

    let main = &body["trees"][0];
    assert_eq!(main["isMain"], true, "git lists the project's own checkout first");
    assert_eq!(main["branch"], "main");

    let one = tree_named(&body, "one");
    assert_eq!(one["isMain"], false);
    assert_eq!(one["branch"], "reading");
    assert_eq!(one["path"], first.canonicalize().unwrap().display().to_string());
    assert_eq!(one["dirty"], true, "a file was written and never saved there");
    assert_eq!(one["ahead"], 0);

    let two = tree_named(&body, "two");
    assert_eq!(two["branch"], "writing");
    assert_eq!(two["dirty"], false);
    assert_eq!(
        two["ahead"], 1,
        "measured against the branch the project's own checkout is on"
    );
    assert_eq!(two["behind"], 0);
}

#[tokio::test]
async fn a_worktree_is_made_on_a_branch_that_already_exists() {
    let repo = a_project_with_history();
    run(repo.path(), &["branch", "already-here"]);

    let (code, made) = make_tree(&repo, "reading-room", "already-here", false, None).await;
    assert_eq!(code, StatusCode::OK, "{made}");
    assert_eq!(made["name"], "reading-room");
    assert_eq!(made["branch"], "already-here");
    assert_eq!(made["isMain"], false);

    let where_it_went = repo.path().join("worktrees").join("reading-room");
    assert!(where_it_went.join("kept.txt").exists(), "the branch is checked out there");
    assert_eq!(
        run(&where_it_went, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "already-here"
    );

    let (_, body) = trees_of(&repo).await;
    assert_eq!(tree_named(&body, "reading-room")["branch"], "already-here");
}

#[tokio::test]
async fn a_worktree_can_start_a_new_branch_off_a_base_that_is_not_the_current_one() {
    let repo = a_project_with_history();
    let at = repo.path();
    // A base with something on it that `main` has never seen.
    run(at, &["checkout", "-q", "-b", "older"]);
    put(at, "only-on-older.txt", "here\n");
    save_all(at, "a commit only the base carries");
    run(at, &["checkout", "-q", "main"]);

    let (code, made) = make_tree(&repo, "fresh", "new-branch", true, Some("older")).await;
    assert_eq!(code, StatusCode::OK, "{made}");
    assert_eq!(made["branch"], "new-branch");

    let where_it_went = repo.path().join("worktrees").join("fresh");
    assert_eq!(
        run(&where_it_went, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "new-branch"
    );
    assert!(
        where_it_went.join("only-on-older.txt").exists(),
        "the new branch starts from the base it was given, not from HEAD"
    );
    assert_eq!(
        made["ahead"], 1,
        "one commit the project's own checkout has not got"
    );
}

#[tokio::test]
async fn a_name_a_worktree_already_has_is_refused_rather_than_taken_over() {
    let repo = a_project_with_history();
    run(repo.path(), &["branch", "first"]);
    run(repo.path(), &["branch", "second"]);
    let (code, _) = make_tree(&repo, "taken", "first", false, None).await;
    assert_eq!(code, StatusCode::OK);

    let (again, said) = make_tree(&repo, "taken", "second", false, None).await;
    assert_eq!(again, StatusCode::CONFLICT);
    assert!(
        said["error"].as_str().expect("git's own words").contains("taken"),
        "the refusal names the worktree already using it: {said}"
    );
    assert_eq!(
        run(&repo.path().join("worktrees").join("taken"), &["rev-parse", "--abbrev-ref", "HEAD"]),
        "first",
        "the one that was there is untouched"
    );
}

#[tokio::test]
async fn a_name_that_names_nothing_at_all_is_refused() {
    let repo = a_project_with_history();
    run(repo.path(), &["branch", "work"]);

    for name in ["..", "", "   ", "/", "./.."] {
        let (code, said) = make_tree(&repo, name, "work", false, None).await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "{name:?} was allowed: {said}");
    }

    let (code, said) = drop_tree(&repo, "../escaped", false).await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "removing is limited to a folder name: {said}");
}

#[tokio::test]
async fn a_name_with_a_separator_in_it_is_a_name_and_makes_one_flat_folder() {
    let repo = a_project_with_history();
    let at = repo.path();
    run(at, &["branch", "work"]);
    run(at, &["branch", "other"]);

    // The name a worktree is given usually follows its branch, and branches
    // are named like this. The slash is part of the name, not a folder.
    let (code, made) = make_tree(&repo, "feat/login", "work", false, None).await;
    assert_eq!(code, StatusCode::OK, "{made}");
    assert_eq!(made["name"], "feat-login");
    assert!(at.join("worktrees").join("feat-login").exists());
    assert!(
        !at.join("worktrees").join("feat").exists(),
        "no folder inside a folder was made: {made}"
    );

    // And a name that tries to climb still lands in the one place they go.
    let (code, made) = make_tree(&repo, "../escaped", "other", false, None).await;
    assert_eq!(code, StatusCode::OK, "{made}");
    assert_eq!(made["name"], "escaped");
    assert!(at.join("worktrees").join("escaped").exists());
    assert!(
        !at.parent().expect("a parent").join("escaped").exists(),
        "nothing was made beside the project"
    );
}

#[tokio::test]
async fn a_project_that_already_keeps_its_worktrees_somewhere_keeps_them_there() {
    let repo = a_project_with_history();
    let at = repo.path();
    run(at, &["branch", "one"]);
    run(at, &["branch", "two"]);
    // This project's habit is a hidden directory, and one it keeps beside the
    // checkout would be followed the same way.
    let habit = at.join(".worktrees");
    run(at, &["worktree", "add", &habit.join("one").display().to_string(), "one"]);

    let (code, body) = trees_of(&repo).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(
        body["place"],
        habit.display().to_string(),
        "where a new one would go is said before anything is made"
    );

    let (code, made) = make_tree(&repo, "two", "two", false, None).await;
    assert_eq!(code, StatusCode::OK, "{made}");
    assert!(
        habit.join("two").exists(),
        "the new one joined the others rather than starting a second habit at {made}"
    );
    assert!(!at.join("worktrees").exists());
}

#[tokio::test]
async fn the_place_worktrees_go_is_kept_out_of_the_project_history() {
    let repo = a_project_with_history();
    run(repo.path(), &["branch", "work"]);
    let (code, _) = make_tree(&repo, "somewhere", "work", false, None).await;
    assert_eq!(code, StatusCode::OK);

    let ignored = fs::read_to_string(repo.path().join(".gitignore")).expect("a .gitignore");
    assert!(ignored.lines().any(|line| line.trim() == "/worktrees/"), "{ignored}");
    let (_, after) = status_of(&repo).await;
    assert_eq!(
        after["untracked"].as_array().expect("a list").len(),
        1,
        "only the .gitignore itself is new; the worktree's own files are not: {after}"
    );
}

#[tokio::test]
async fn taking_a_worktree_away_leaves_the_branch_it_was_on() {
    let repo = a_project_with_history();
    run(repo.path(), &["branch", "still-wanted"]);
    let (code, _) = make_tree(&repo, "going", "still-wanted", false, None).await;
    assert_eq!(code, StatusCode::OK);

    let (code, said) = drop_tree(&repo, "going", false).await;
    assert_eq!(code, StatusCode::OK, "{said}");
    assert!(!repo.path().join("worktrees").join("going").exists());

    let (_, branches) = branches_of(&repo).await;
    assert!(
        branches["branches"]
            .as_array()
            .expect("a list")
            .iter()
            .any(|branch| branch["name"] == "still-wanted"),
        "the work on it was never spoken about: {branches}"
    );

    let (missing, said) = drop_tree(&repo, "going", false).await;
    assert_eq!(missing, StatusCode::NOT_FOUND, "{said}");
}

#[tokio::test]
async fn the_projects_own_checkout_is_not_a_worktree_anyone_can_remove() {
    let repo = a_project_with_history();
    let its_own_name = repo
        .path()
        .canonicalize()
        .expect("a real path")
        .file_name()
        .expect("a name")
        .to_string_lossy()
        .into_owned();

    let (code, said) = drop_tree(&repo, &its_own_name, true).await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{said}");
    assert!(repo.path().join("kept.txt").exists(), "the project is still there");
}

#[tokio::test]
async fn unsaved_work_in_a_worktree_stops_it_being_taken_away_until_that_is_said() {
    let repo = a_project_with_history();
    run(repo.path(), &["branch", "busy"]);
    let (code, _) = make_tree(&repo, "busy-tree", "busy", false, None).await;
    assert_eq!(code, StatusCode::OK);
    let inside = repo.path().join("worktrees").join("busy-tree");
    put(&inside, "kept.txt", "changed and never saved\n");

    // git's own refusal, with its own words and the code every other route in
    // this file answers a refusing git with.
    let (refused, said) = drop_tree(&repo, "busy-tree", false).await;
    assert_eq!(refused, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
    assert!(inside.exists(), "the unsaved work is still on disk");

    let (forced, said) = drop_tree(&repo, "busy-tree", true).await;
    assert_eq!(forced, StatusCode::OK, "{said}");
    assert!(!inside.exists());
}

// ----------------------------------------------------------------------------
// What checkout a working directory is in (bw-ov7a.4)
// ----------------------------------------------------------------------------

#[tokio::test]
async fn a_working_directory_names_the_checkout_it_is_in_and_the_branch_it_has_out() {
    let repo = a_project_with_history();
    let at = repo.path();
    let tree = at.join("worktrees").join("reading-room");
    run(at, &["worktree", "add", &tree.display().to_string(), "-b", "reading-room"]);
    fs::create_dir_all(tree.join("server").join("src")).expect("a folder deep in the worktree");

    // The project itself: its own folder, and the branch it was seeded on.
    let here = git::checkout_at(at).await.expect("the project is a checkout");
    assert_eq!(here.folder, at.file_name().unwrap().to_string_lossy());
    assert_eq!(here.branch.as_deref(), Some("main"));

    // A worktree names itself, not the project it hangs off.
    let there = git::checkout_at(&tree).await.expect("a worktree is a checkout");
    assert_eq!(there.folder, "reading-room");
    assert_eq!(there.branch.as_deref(), Some("reading-room"));

    // And a chat working two folders down is still working in that worktree,
    // which is the whole reason the folder's own name is not the answer.
    let deep = git::checkout_at(&tree.join("server").join("src"))
        .await
        .expect("a folder inside a worktree is inside its checkout");
    assert_eq!(deep.folder, "reading-room");
    assert_eq!(deep.branch.as_deref(), Some("reading-room"));
    assert_eq!(deep.root, there.root);
}

#[tokio::test]
async fn a_detached_checkout_carries_no_branch_and_a_plain_folder_carries_nothing() {
    let repo = a_project_with_history();
    let at = repo.path();
    let head = run(at, &["rev-parse", "HEAD"]).trim().to_string();
    run(at, &["checkout", "--detach", &head]);

    let loose = git::checkout_at(at).await.expect("a detached checkout is still a checkout");
    assert_eq!(loose.branch, None, "`HEAD` is not a branch name");
    assert_eq!(loose.folder, at.file_name().unwrap().to_string_lossy());

    // Somewhere that is not a repository at all answers nothing rather than
    // guessing at the folder's name. Not `scratch()`: the crate's own target
    // directory is inside this repository, and git would answer for it.
    let plain = TempDir::new().expect("a folder in no repository");
    assert_eq!(git::checkout_at(plain.path()).await, None);
}

// ----------------------------------------------------------------------------
// GET /api/git/diff (bw-rx1y.2)
// ----------------------------------------------------------------------------

async fn diff_of(dir: &TempDir) -> (StatusCode, Value) {
    answered(git::diff(GitQuery(git::DiffParams { path: here(dir), file: None })).await).await
}

/// The one file in the answer with this path, or a failure naming what was
/// there instead — a missing entry is otherwise an index panic with nothing
/// in it about which file was looked for.
fn the_file<'a>(body: &'a Value, path: &str) -> &'a Value {
    let files = body["files"].as_array().expect("a list of files");
    files
        .iter()
        .find(|file| file["path"] == path)
        .unwrap_or_else(|| {
            let named: Vec<&str> = files
                .iter()
                .filter_map(|file| file["path"].as_str())
                .collect();
            panic!("no entry for {path}; the answer named {named:?}")
        })
}

/// Every kind of change at once, against a real repository: what the route is
/// for is everything in one read, so it is asserted as one.
#[tokio::test]
async fn every_kind_of_working_tree_change_is_answered_for_with_its_own_hunks() {
    let repo = a_repo();
    put(repo.path(), "edited.txt", "one\ntwo\nthree\nfour\n");
    put(repo.path(), "gone.txt", "deleted line\n");
    put(repo.path(), "was-here.txt", "moved, unchanged\n");
    // Bytes no editor would show and git will not diff as text.
    fs::write(repo.path().join("photo.bin"), [0u8, 1, 2, 0, 255, 0]).expect("the bytes");
    save_all(repo.path(), "the starting point");

    // Modified, and left unstaged.
    put(repo.path(), "edited.txt", "one\nTWO\nthree\nfour\n");
    // Added: a new file that has been picked to be saved, which is not the
    // same thing as an untracked one and must not read as one.
    put(repo.path(), "staged-new.txt", "new file\n");
    run(repo.path(), &["add", "staged-new.txt"]);
    // Untracked: git has never been told about it.
    put(repo.path(), "never-told.txt", "nobody added me\nsecond line\n");
    // Deleted.
    run(repo.path(), &["rm", "-q", "gone.txt"]);
    // Renamed, with the content left alone so git scores it a pure rename.
    run(repo.path(), &["mv", "was-here.txt", "now-here.txt"]);
    // Binary, changed.
    fs::write(repo.path().join("photo.bin"), [0u8, 9, 9, 0, 7, 0]).expect("the bytes");

    let (code, body) = diff_of(&repo).await;
    assert_eq!(code, StatusCode::OK, "{body}");

    let files = body["files"].as_array().expect("a list of files");
    let named: Vec<&str> = files
        .iter()
        .filter_map(|file| file["path"].as_str())
        .collect();
    // Ordered by path, so the same repository always reads the same way.
    assert_eq!(
        named,
        vec![
            "edited.txt",
            "gone.txt",
            "never-told.txt",
            "now-here.txt",
            "photo.bin",
            "staged-new.txt",
        ]
    );

    let edited = the_file(&body, "edited.txt");
    assert_eq!(edited["status"], "modified");
    assert_eq!(edited["oldPath"], Value::Null);
    assert_eq!(edited["additions"], 1);
    assert_eq!(edited["deletions"], 1);
    assert_eq!(edited["binary"], false);
    let hunks = edited["hunks"].as_array().expect("hunks");
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks[0]["oldStart"], 1);
    assert_eq!(hunks[0]["oldLines"], 4);
    assert_eq!(hunks[0]["newStart"], 1);
    assert_eq!(hunks[0]["newLines"], 4);
    let lines = hunks[0]["lines"].as_array().expect("lines");
    let read: Vec<(&str, &str)> = lines
        .iter()
        .map(|line| {
            (
                line["kind"].as_str().expect("a kind"),
                line["text"].as_str().expect("some text"),
            )
        })
        .collect();
    assert_eq!(
        read,
        vec![
            ("context", "one"),
            ("removed", "two"),
            ("added", "TWO"),
            ("context", "three"),
            ("context", "four"),
        ]
    );

    let staged_new = the_file(&body, "staged-new.txt");
    assert_eq!(staged_new["status"], "added");
    assert_eq!(staged_new["oldPath"], Value::Null);
    assert_eq!(staged_new["additions"], 1);
    assert_eq!(staged_new["deletions"], 0);
    assert_eq!(staged_new["binary"], false);
    assert_eq!(staged_new["hunks"][0]["oldStart"], 0);
    assert_eq!(staged_new["hunks"][0]["oldLines"], 0);
    assert_eq!(staged_new["hunks"][0]["newStart"], 1);
    assert_eq!(staged_new["hunks"][0]["newLines"], 1);
    assert_eq!(staged_new["hunks"][0]["lines"][0]["kind"], "added");
    assert_eq!(staged_new["hunks"][0]["lines"][0]["text"], "new file");

    // A file git has never been told about is not in `git diff HEAD` at all;
    // it is only here because it was diffed against nothing separately.
    let untracked = the_file(&body, "never-told.txt");
    assert_eq!(untracked["status"], "untracked");
    assert_eq!(untracked["oldPath"], Value::Null);
    assert_eq!(untracked["additions"], 2);
    assert_eq!(untracked["deletions"], 0);
    assert_eq!(untracked["binary"], false);
    assert_eq!(untracked["hunks"][0]["lines"][1]["text"], "second line");

    let deleted = the_file(&body, "gone.txt");
    assert_eq!(deleted["status"], "deleted");
    assert_eq!(deleted["oldPath"], Value::Null);
    assert_eq!(deleted["additions"], 0);
    assert_eq!(deleted["deletions"], 1);
    assert_eq!(deleted["binary"], false);
    assert_eq!(deleted["hunks"][0]["newStart"], 0);
    assert_eq!(deleted["hunks"][0]["newLines"], 0);
    assert_eq!(deleted["hunks"][0]["lines"][0]["kind"], "removed");
    assert_eq!(deleted["hunks"][0]["lines"][0]["text"], "deleted line");

    // A rename is one entry under its new name, saying where it came from —
    // not a delete and an add that a reader has to pair up themselves.
    let renamed = the_file(&body, "now-here.txt");
    assert_eq!(renamed["status"], "renamed");
    assert_eq!(renamed["oldPath"], "was-here.txt");
    assert_eq!(renamed["additions"], 0);
    assert_eq!(renamed["deletions"], 0);
    assert_eq!(renamed["binary"], false);
    assert_eq!(renamed["hunks"].as_array().expect("hunks").len(), 0);

    let binary = the_file(&body, "photo.bin");
    assert_eq!(binary["status"], "modified");
    assert_eq!(binary["binary"], true);
    assert_eq!(binary["additions"], 0);
    assert_eq!(binary["deletions"], 0);
    assert_eq!(binary["hunks"].as_array().expect("hunks").len(), 0);
}

/// A file picked to be saved and then edited again is one file, and the answer
/// carries both halves of what it is doing — which is what `git diff HEAD`
/// says and what "everything this chat changed" means.
#[tokio::test]
async fn a_file_staged_and_then_edited_again_is_answered_for_once_against_head() {
    let repo = a_repo();
    put(repo.path(), "twice.txt", "one\ntwo\n");
    save_all(repo.path(), "the starting point");

    put(repo.path(), "twice.txt", "one\nTWO\n");
    run(repo.path(), &["add", "twice.txt"]);
    put(repo.path(), "twice.txt", "one\nTWO\nthree\n");

    let (code, body) = diff_of(&repo).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(body["files"].as_array().expect("files").len(), 1);
    let file = the_file(&body, "twice.txt");
    assert_eq!(file["status"], "modified");
    assert_eq!(file["additions"], 2);
    assert_eq!(file["deletions"], 1);
}

/// A project nobody has saved anything in yet has no HEAD to compare against.
/// The empty tree stands in for it, so the answer is every file it holds
/// rather than `fatal: bad revision 'HEAD'`.
#[tokio::test]
async fn a_project_with_nothing_saved_in_it_yet_reads_as_all_new() {
    let repo = a_repo();
    put(repo.path(), "picked.txt", "picked to be saved\n");
    run(repo.path(), &["add", "picked.txt"]);
    put(repo.path(), "loose.txt", "never added\n");

    let (code, body) = diff_of(&repo).await;
    assert_eq!(code, StatusCode::OK, "{body}");

    let picked = the_file(&body, "picked.txt");
    assert_eq!(picked["status"], "added");
    assert_eq!(picked["additions"], 1);
    assert_eq!(picked["hunks"][0]["lines"][0]["text"], "picked to be saved");

    let loose = the_file(&body, "loose.txt");
    assert_eq!(loose["status"], "untracked");
    assert_eq!(loose["additions"], 1);
}

/// A repository with nothing changed at all answers with an empty list, not
/// with a refusal and not with a null.
#[tokio::test]
async fn a_clean_project_answers_with_nothing_changed() {
    let repo = a_project_with_history();

    let (code, body) = diff_of(&repo).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(body["files"].as_array().expect("a list"), &Vec::<Value>::new());
}

/// A file a merge left unresolved is named for what it is, so the panel does
/// not draw the conflict markers as an ordinary modification.
#[tokio::test]
async fn a_file_a_merge_left_unresolved_is_called_conflicted() {
    let repo = a_repo();
    put(repo.path(), "fought-over.txt", "the original\n");
    save_all(repo.path(), "the starting point");

    run(repo.path(), &["checkout", "-q", "-b", "theirs"]);
    put(repo.path(), "fought-over.txt", "their line\n");
    save_all(repo.path(), "their change");

    run(repo.path(), &["checkout", "-q", "main"]);
    put(repo.path(), "fought-over.txt", "our line\n");
    save_all(repo.path(), "our change");

    run_anyway(repo.path(), &["merge", "theirs"]);

    let (code, body) = diff_of(&repo).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(the_file(&body, "fought-over.txt")["status"], "conflicted");
}

/// The path jail and the refusal shape are the ones every other route in this
/// file uses; nothing about the diff loosens them.
#[tokio::test]
async fn a_directory_that_is_not_there_is_refused_the_way_every_other_read_is() {
    let (code, body) = answered(
        git::diff(GitQuery(git::DiffParams {
            path: "/definitely/not/a/place".to_string(),
            file: None,
        }))
        .await,
    )
    .await;
    assert!(
        code == StatusCode::BAD_REQUEST || code == StatusCode::FORBIDDEN,
        "{code} {body}"
    );
    assert!(body["error"].is_string(), "{body}");
}

/// Switching away from work that has not been saved (bw-ov7a.8).
///
/// The panel now moves the checkout itself, so the one refusal that matters is
/// the one that would cost somebody their afternoon: git will not carry an
/// unsaved change onto a branch whose copy of that file is different, and what
/// it says about it is what the user has to be shown.
#[tokio::test]
async fn a_move_that_would_lose_unsaved_work_is_refused_in_gits_own_words() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "one\n");
    save_all(at, "first");

    // A branch whose copy of that file says something else.
    run(at, &["checkout", "-q", "-b", "other-line"]);
    put(at, "kept.txt", "something else\n");
    save_all(at, "the other line's own version");
    run(at, &["checkout", "-q", "main"]);

    // And an unsaved change to it here.
    put(at, "kept.txt", "one\nand something unsaved\n");

    let (code, refused) = answered(
        git::checkout(GitJson(git::CheckoutRequest {
            path: here(&repo),
            branch: "other-line".to_string(),
            create: false,
            track: false,
        }))
        .await,
    )
    .await;
    assert!(!code.is_success(), "the move must not be made: {refused}");
    let said = refused["error"].as_str().expect("git's own sentence");
    assert!(said.contains("would be overwritten"), "{said}");
    assert!(said.contains("kept.txt"), "the file at risk is named: {said}");

    // And nothing moved: the work is still here, on the branch it was written on.
    assert_eq!(run(at, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    assert_eq!(
        std::fs::read_to_string(at.join("kept.txt")).expect("the file"),
        "one\nand something unsaved\n"
    );
}

// ----------------------------------------------------------------------------
// A folder with no repository
// ----------------------------------------------------------------------------

/// A folder git finds no repository for.
///
/// The scratch folders live under the crate's target directory, which is
/// itself inside this project's checkout, so git is told to stop looking
/// before it climbs out of them.
fn a_plain_folder() -> TempDir {
    let dir = scratch();
    let base = dir.path().parent().expect("the scratch base").to_path_buf();
    std::env::set_var("GIT_CEILING_DIRECTORIES", base);
    dir
}

async fn init_at(dir: &TempDir) -> (StatusCode, Value) {
    answered(git::init(GitJson(git::InitRequest { path: here(dir) })).await).await
}

#[tokio::test]
async fn a_folder_with_no_repository_is_told_apart_from_every_other_refusal() {
    let dir = a_plain_folder();

    let (code, body) = status_of(&dir).await;

    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["notARepository"], true, "{body}");
    assert!(body["error"].as_str().is_some_and(|said| !said.is_empty()));
}

/// The new-chat dialog reads worktrees and branches of whatever folder the
/// project is, and leaves the worktree choice out when this mark says there
/// is no repository — rather than printing git's complaint at the user.
#[tokio::test]
async fn worktrees_and_branches_of_a_plain_folder_carry_the_mark() {
    let dir = a_plain_folder();

    for (code, body) in [trees_of(&dir).await, branches_of(&dir).await] {
        assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["notARepository"], true, "{body}");
    }
}

/// A chat opened in a plain folder asks for its uncommitted changes like any
/// other. `git diff HEAD` outside a repository prints its whole usage text, so
/// the answer must carry the mark for the pane to say so in a line instead.
#[tokio::test]
async fn the_diff_of_a_plain_folder_carries_the_mark() {
    let dir = a_plain_folder();

    let (code, body) = diff_of(&dir).await;

    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["notARepository"], true, "{body}");
}

#[tokio::test]
async fn a_repository_never_carries_the_mark() {
    let dir = a_repo();

    let (code, body) = status_of(&dir).await;

    assert_eq!(code, StatusCode::OK);
    assert!(body.get("notARepository").is_none());
}

#[tokio::test]
async fn init_makes_a_repository_the_panel_can_read() {
    let dir = a_plain_folder();
    put(dir.path(), "notes.txt", "one\n");

    let (code, body) = init_at(&dir).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert!(dir.path().join(".git").is_dir());

    let (code, body) = status_of(&dir).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(body["untracked"][0]["path"], "notes.txt");
}

#[tokio::test]
async fn init_is_refused_inside_a_repository() {
    let dir = a_repo();
    fs::create_dir_all(dir.path().join("inner")).expect("a folder inside");

    let inner = dir.path().join("inner").display().to_string();
    let (code, body) = answered(git::init(GitJson(git::InitRequest { path: inner })).await).await;

    assert_eq!(code, StatusCode::CONFLICT, "{body}");
    assert!(!dir.path().join("inner/.git").exists());
}

// ----------------------------------------------------------------------------
// What the panel does beyond stage and commit (bw-7s0up)
// ----------------------------------------------------------------------------

fn only(path: &TempDir) -> git::PathRequest {
    git::PathRequest {
        path: here(path),
        passphrase: None,
    }
}

async fn stash_at(dir: &TempDir, pop: bool) -> (StatusCode, Value) {
    answered(git::stash(GitJson(git::StashRequest { path: here(dir), pop })).await).await
}

async fn discard_staged(dir: &TempDir, files: &[&str]) -> (StatusCode, Value) {
    answered(
        git::discard(GitJson(git::FilesRequest {
            path: here(dir),
            files: files.iter().map(|f| (*f).to_string()).collect(),
            all: false,
            staged: true,
        }))
        .await,
    )
    .await
}

async fn resolve(dir: &TempDir, file: &str, side: &str) -> (StatusCode, Value) {
    answered(
        git::resolve(GitJson(git::ResolveRequest {
            path: here(dir),
            files: vec![file.to_string()],
            side: side.to_string(),
        }))
        .await,
    )
    .await
}

async fn operate(dir: &TempDir, action: &str) -> (StatusCode, Value) {
    answered(
        git::operation(GitJson(git::OperationRequest {
            path: here(dir),
            action: action.to_string(),
        }))
        .await,
    )
    .await
}

/// A repository stopped in the middle of a merge: `both.txt` changed on both
/// sides, and `gone.txt` changed here and deleted there.
fn a_merge_in_conflict() -> TempDir {
    let repo = a_repo();
    let at = repo.path();
    put(at, "both.txt", "base\n");
    put(at, "gone.txt", "base\n");
    save_all(at, "base");
    run(at, &["checkout", "-q", "-b", "theirs"]);
    put(at, "both.txt", "theirs\n");
    fs::remove_file(at.join("gone.txt")).expect("the file is deleted");
    save_all(at, "their side");
    run(at, &["checkout", "-q", "main"]);
    put(at, "both.txt", "ours\n");
    put(at, "gone.txt", "ours\n");
    save_all(at, "our side");
    run_anyway(at, &["merge", "theirs"]);
    repo
}

#[tokio::test]
async fn the_status_says_whether_there_is_a_remote_and_a_commit() {
    let repo = a_repo();
    let (_, body) = status_of(&repo).await;
    assert_eq!(body["hasRemote"], false, "{body}");
    assert_eq!(body["hasCommits"], false, "{body}");
    assert_eq!(body["stashes"], 0);
    assert_eq!(body["operation"], Value::Null);

    put(repo.path(), "a.txt", "one\n");
    save_all(repo.path(), "first");
    let shared = a_shared_copy();
    let (code, said) = answered(
        git::add_remote(GitJson(git::RemoteRequest {
            path: here(&repo),
            url: here(&shared),
            name: None,
        }))
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{said}");
    assert_eq!(run(repo.path(), &["remote", "get-url", "origin"]), here(&shared));

    let (_, body) = status_of(&repo).await;
    assert_eq!(body["hasRemote"], true, "{body}");
    assert_eq!(body["hasCommits"], true, "{body}");
}

#[tokio::test]
async fn a_remote_needs_a_url_and_not_a_switch() {
    let repo = a_repo();
    for url in ["  ", "--upload-pack=touch /tmp/x"] {
        let (code, _) = answered(
            git::add_remote(GitJson(git::RemoteRequest {
                path: here(&repo),
                url: url.to_string(),
                name: None,
            }))
            .await,
        )
        .await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "{url:?}");
    }
    assert_eq!(run(repo.path(), &["remote"]), "");
}

#[tokio::test]
async fn picking_a_remote_branch_makes_a_local_one_that_follows_it() {
    let shared = a_shared_copy();
    let repo = a_repo();
    let at = repo.path();
    put(at, "a.txt", "one\n");
    save_all(at, "first");
    run(at, &["remote", "add", "origin", &here(&shared)]);
    run(at, &["push", "-q", "-u", "origin", "main"]);
    run(at, &["push", "-q", "origin", "main:feature"]);
    run(at, &["fetch", "-q"]);

    let (code, said) = answered(
        git::checkout(GitJson(git::CheckoutRequest {
            path: here(&repo),
            branch: "origin/feature".to_string(),
            create: false,
            track: true,
        }))
        .await,
    )
    .await;

    assert_eq!(code, StatusCode::OK, "{said}");
    let (_, body) = status_of(&repo).await;
    assert_eq!(body["branch"], "feature");
    assert_eq!(body["upstream"], "origin/feature");
    assert_eq!(body["detached"], false);
}

#[tokio::test]
async fn a_stash_takes_every_change_and_a_pop_brings_them_back() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "a.txt", "one\n");
    save_all(at, "first");
    put(at, "a.txt", "two\n");
    put(at, "new.txt", "new\n");

    let (code, said) = stash_at(&repo, false).await;
    assert_eq!(code, StatusCode::OK, "{said}");
    let (_, body) = status_of(&repo).await;
    assert_eq!(body["stashes"], 1, "{body}");
    assert!(named(&body, "unstaged").is_empty() && named(&body, "untracked").is_empty(), "{body}");
    assert!(!at.join("new.txt").exists(), "an untracked file is stashed too");

    let (code, said) = stash_at(&repo, true).await;
    assert_eq!(code, StatusCode::OK, "{said}");
    let (_, body) = status_of(&repo).await;
    assert_eq!(body["stashes"], 0, "{body}");
    assert_eq!(reads(at, "a.txt"), "two\n");
    assert_eq!(reads(at, "new.txt"), "new\n");
}

#[tokio::test]
async fn discarding_a_staged_file_puts_it_back_to_the_last_commit() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "kept.txt", "one\n");
    put(at, "moved.txt", "a file long enough to be seen as the same file when it moves\n");
    save_all(at, "first");

    // Staged, then changed again: both halves go.
    put(at, "kept.txt", "two\n");
    run(at, &["add", "kept.txt"]);
    put(at, "kept.txt", "three\n");
    // Added since the last commit: nothing to go back to.
    put(at, "added.txt", "new\n");
    run(at, &["add", "added.txt"]);
    // A staged rename is two paths.
    run(at, &["mv", "moved.txt", "renamed.txt"]);

    let (code, said) =
        discard_staged(&repo, &["kept.txt", "added.txt", "renamed.txt", "moved.txt"]).await;

    assert_eq!(code, StatusCode::OK, "{said}");
    assert_eq!(reads(at, "kept.txt"), "one\n");
    assert!(!at.join("added.txt").exists());
    assert!(!at.join("renamed.txt").exists());
    assert!(at.join("moved.txt").exists());
    assert_eq!(run(at, &["status", "--porcelain"]), "");
}

#[tokio::test]
async fn a_staged_file_is_discarded_before_the_first_commit_too() {
    let repo = a_repo();
    put(repo.path(), "first.txt", "one\n");
    run(repo.path(), &["add", "first.txt"]);

    let (code, said) = discard_staged(&repo, &["first.txt"]).await;

    assert_eq!(code, StatusCode::OK, "{said}");
    assert!(!repo.path().join("first.txt").exists());
}

#[tokio::test]
async fn a_conflict_is_settled_as_ours_or_as_theirs() {
    let repo = a_merge_in_conflict();
    let at = repo.path();
    let (_, body) = status_of(&repo).await;
    assert_eq!(body["operation"], "merge", "{body}");
    assert_eq!(named(&body, "conflicted").len(), 2, "{body}");

    let (code, said) = resolve(&repo, "both.txt", "theirs").await;
    assert_eq!(code, StatusCode::OK, "{said}");
    assert_eq!(reads(at, "both.txt"), "theirs\n");

    // Their side deleted this one, so taking theirs deletes it.
    let (code, said) = resolve(&repo, "gone.txt", "theirs").await;
    assert_eq!(code, StatusCode::OK, "{said}");
    assert!(!at.join("gone.txt").exists());

    let (_, body) = status_of(&repo).await;
    assert!(named(&body, "conflicted").is_empty(), "{body}");
    assert_eq!(body["operation"], "merge", "the merge still waits to be committed");
}

#[tokio::test]
async fn taking_ours_keeps_what_was_here() {
    let repo = a_merge_in_conflict();
    let at = repo.path();

    for file in ["both.txt", "gone.txt"] {
        let (code, said) = resolve(&repo, file, "ours").await;
        assert_eq!(code, StatusCode::OK, "{said}");
        assert_eq!(reads(at, file), "ours\n");
    }
    let (code, _) = resolve(&repo, "both.txt", "mine").await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn aborting_a_merge_puts_the_branch_back() {
    let repo = a_merge_in_conflict();
    let at = repo.path();

    let (code, said) = operate(&repo, "abort").await;

    assert_eq!(code, StatusCode::OK, "{said}");
    let (_, body) = status_of(&repo).await;
    assert_eq!(body["operation"], Value::Null, "{body}");
    assert!(named(&body, "conflicted").is_empty());
    assert_eq!(reads(at, "both.txt"), "ours\n");

    // Nothing under way is nothing to abort.
    let (code, _) = operate(&repo, "abort").await;
    assert_eq!(code, StatusCode::CONFLICT);
}

#[tokio::test]
async fn a_rebase_goes_on_once_its_conflict_is_settled() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "both.txt", "base\n");
    save_all(at, "base");
    run(at, &["checkout", "-q", "-b", "topic"]);
    put(at, "both.txt", "topic\n");
    save_all(at, "topic change");
    run(at, &["checkout", "-q", "main"]);
    put(at, "both.txt", "main\n");
    save_all(at, "main change");
    run(at, &["checkout", "-q", "topic"]);
    run_anyway(at, &["rebase", "main"]);

    let (_, body) = status_of(&repo).await;
    assert_eq!(body["operation"], "rebase", "{body}");
    // In a rebase "theirs" is the commit being replayed.
    let (code, said) = resolve(&repo, "both.txt", "theirs").await;
    assert_eq!(code, StatusCode::OK, "{said}");
    let (code, said) = operate(&repo, "continue").await;
    assert_eq!(code, StatusCode::OK, "{said}");

    let (_, body) = status_of(&repo).await;
    assert_eq!(body["operation"], Value::Null, "{body}");
    assert_eq!(body["branch"], "topic");
    assert_eq!(reads(at, "both.txt"), "topic\n");
    assert_eq!(run(at, &["log", "--format=%s"]), "topic change\nmain change\nbase");
}

#[tokio::test]
async fn undoing_a_commit_keeps_what_it_saved_staged() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "a.txt", "one\n");
    let first = save_all(at, "first");
    put(at, "a.txt", "two\n");
    save_all(at, "second\n\nWith a body.");

    let (code, body) = answered(git::undo_commit(GitJson(only(&repo))).await).await;

    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(body["message"], "second\n\nWith a body.");
    assert_eq!(run(at, &["rev-parse", "HEAD"]), first);
    assert_eq!(reads(at, "a.txt"), "two\n");
    let (_, status) = status_of(&repo).await;
    assert_eq!(named(&status, "staged"), vec!["a.txt"]);
}

#[tokio::test]
async fn undoing_the_first_commit_leaves_a_repository_with_none() {
    let repo = a_repo();
    let at = repo.path();
    put(at, "a.txt", "one\n");
    save_all(at, "first");

    let (code, body) = answered(git::undo_commit(GitJson(only(&repo))).await).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(body["message"], "first");
    let (_, status) = status_of(&repo).await;
    assert_eq!(status["hasCommits"], false, "{status}");
    assert_eq!(status["branch"], "main");
    assert_eq!(named(&status, "staged"), vec!["a.txt"]);

    // And then there is nothing left to undo.
    let (code, _) = answered(git::undo_commit(GitJson(only(&repo))).await).await;
    assert_eq!(code, StatusCode::CONFLICT);
}
