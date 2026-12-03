//! The Git routes on a checkout the size real ones get.
//!
//! A checkout whose `.gitignore` misses its build output can hold tens of
//! thousands of untracked files. Every route here has to answer for it with a
//! fixed number of git launches, whatever the number of files, and with a
//! bounded amount read from disk. A route that runs git once per file spends
//! the folder's launch budget (`launch.rs`) and is refused with "Atelier is
//! starting git too often", which is what the Git panel showed on such a
//! checkout.

use super::*;

/// A repository under the home folder, where the routes agree to read, with
/// one commit and a name to commit under.
fn a_repository() -> tempfile::TempDir {
    let home = directories::UserDirs::new().unwrap().home_dir().to_path_buf();
    let dir = tempfile::Builder::new()
        .prefix(".atelier-git-scale-test-")
        .tempdir_in(home)
        .unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    git(dir.path(), &["config", "user.name", "Atelier test"]);
    git(dir.path(), &["config", "user.email", "atelier@example.invalid"]);
    git(dir.path(), &["config", "core.autocrlf", "false"]);
    std::fs::write(dir.path().join("kept"), "kept\n").unwrap();
    git(dir.path(), &["add", "kept"]);
    git(dir.path(), &["commit", "-qm", "first"]);
    dir
}

/// git run directly, outside the launch budget the routes draw on.
fn git(repo: &Path, args: &[&str]) -> String {
    let found = crate::routes::find_git().expect("git on the computer running these tests");
    let output = std::process::Command::new(found)
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// What a route answered, as JSON, or what it refused with.
async fn answer_of(answer: Answer) -> Result<serde_json::Value, String> {
    match answer {
        Ok(response) => {
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
            Ok(serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
        }
        Err(refused) => {
            let response = refused.into_response();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
            Err(String::from_utf8_lossy(&bytes).into_owned())
        }
    }
}

/// `GET /api/git/diff` with the query string `query`.
async fn diff_with(query: serde_json::Value) -> Result<serde_json::Value, String> {
    answer_of(diff(GitQuery(serde_json::from_value(query).unwrap())).await).await
}

fn files_of(answer: &serde_json::Value) -> Vec<serde_json::Value> {
    answer["files"].as_array().cloned().unwrap_or_default()
}

fn untracked_in(answer: &serde_json::Value) -> Vec<serde_json::Value> {
    files_of(answer).into_iter().filter(|file| file["status"] == "untracked").collect()
}

/// 3,000 untracked files are one diff, not 3,000 launches of git.
#[tokio::test]
async fn a_diff_over_thousands_of_untracked_files_answers() {
    let dir = a_repository();
    let out = dir.path().join("target-audit");
    std::fs::create_dir_all(&out).unwrap();
    for n in 0..3_000 {
        std::fs::write(out.join(format!("{n}.txt")), format!("built {n}\n")).unwrap();
    }

    let answer = diff_with(serde_json::json!({ "path": dir.path() })).await;

    let answer = answer.unwrap_or_else(|said| panic!("the diff was refused: {said}"));
    assert_eq!(untracked_in(&answer).len(), 3_000, "every untracked file is listed");
}

/// The patch of an untracked file is the one `git diff --no-index` writes,
/// whatever is in it: text with and without its last newline, an empty file,
/// a binary one, Windows line endings, a name outside ASCII, a name with a
/// space, and a symbolic link.
#[tokio::test]
async fn an_untracked_file_reads_the_way_git_shows_it() {
    let dir = a_repository();
    let repo = dir.path();
    std::fs::write(repo.join("plain.txt"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(repo.join("no-last-newline.txt"), "one\ntwo").unwrap();
    std::fs::write(repo.join("empty.txt"), "").unwrap();
    std::fs::write(repo.join("binary.bin"), b"\x89PNG\r\n\x1a\n\0\0\0data").unwrap();
    std::fs::write(repo.join("windows.txt"), "one\r\ntwo\r\n").unwrap();
    std::fs::write(repo.join("naïve.txt"), "café\n").unwrap();
    std::fs::write(repo.join("with space.txt"), "spaced\n").unwrap();
    std::fs::create_dir_all(repo.join("deep/er")).unwrap();
    std::fs::write(repo.join("deep/er/nested.rs"), "fn main() {}\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("plain.txt", repo.join("link")).unwrap();

    let answer = diff_with(serde_json::json!({ "path": repo })).await.unwrap();

    let names = [
        "plain.txt",
        "no-last-newline.txt",
        "empty.txt",
        "binary.bin",
        "windows.txt",
        "naïve.txt",
        "with space.txt",
        "deep/er/nested.rs",
        #[cfg(unix)]
        "link",
    ];
    let found = untracked_in(&answer);
    for name in names {
        let found = found
            .iter()
            .find(|file| file["path"] == name)
            .unwrap_or_else(|| panic!("{name} is not in the diff"));
        let found_bin = crate::routes::find_git().unwrap();
        let output = std::process::Command::new(found_bin)
            .args(["diff", "--no-index"])
            .args(PATCH_SWITCHES)
            .args(["--", "/dev/null", name])
            .current_dir(repo)
            .output()
            .unwrap();
        let mut expected = read_unified_patch(&String::from_utf8_lossy(&output.stdout))
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("git wrote no patch for {name}"));
        expected.status = "untracked".to_string();
        expected.path = name.to_string();
        expected.old_path = None;
        let expected = serde_json::to_value(&expected).unwrap();
        for field in ["additions", "deletions", "binary", "hunks", "oldPath", "status"] {
            assert_eq!(found[field], expected[field], "{name}: {field}");
        }
    }
}

/// A file too large to be worth reading is listed with its size, and nothing
/// of it is read.
#[tokio::test]
async fn an_untracked_file_too_large_to_show_is_named_and_not_read() {
    let dir = a_repository();
    let line = "a line of generated output that nobody will read\n";
    let big = line.repeat(3 * 1024 * 1024 / line.len() + 1);
    std::fs::write(dir.path().join("generated.txt"), &big).unwrap();

    let answer = diff_with(serde_json::json!({ "path": dir.path() })).await.unwrap();

    let found = untracked_in(&answer);
    let file = found.iter().find(|file| file["path"] == "generated.txt").expect("the large file is listed");
    assert_eq!(file["omitted"], "large", "no omitted mark: {}", file["omitted"]);
    assert_eq!(file["bytes"], big.len() as u64);
    assert_eq!(file["hunks"], serde_json::json!([]));
}

/// Past a budget, untracked files are listed without their contents, so a
/// diff reads a bounded amount from disk however much is untracked.
#[tokio::test]
async fn untracked_files_past_the_budget_are_named_without_their_contents() {
    let dir = a_repository();
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let body = "x".repeat(99) + "\n";
    let body = body.repeat(200);
    for n in 0..400 {
        std::fs::write(out.join(format!("{n:03}.txt")), &body).unwrap();
    }

    let answer = diff_with(serde_json::json!({ "path": dir.path() })).await.unwrap();

    let found = untracked_in(&answer);
    assert_eq!(found.len(), 400, "every file is listed");
    let omitted = found.iter().filter(|file| file["omitted"] == "many").count();
    assert!(omitted > 0, "no file was omitted, so all 8 MB were read");
    let shown = found.iter().filter(|file| file["omitted"].is_null()).count();
    assert!(shown > 0, "no file was shown at all");
    let read: usize = shown * body.len();
    assert!(read <= 4 * 1024 * 1024, "{read} bytes of contents were served");
    // The ones shown come first by path, so the same files are shown on every
    // read and the list does not change under the reader.
    let first_omitted = found.iter().position(|file| file["omitted"] == "many").unwrap();
    assert!(found[first_omitted..].iter().all(|file| file["omitted"] == "many"));
}

/// A file left out of the diff can be asked for by name, and comes back whole.
#[tokio::test]
async fn one_file_can_be_asked_for_by_name() {
    let dir = a_repository();
    let line = "generated\n";
    let big = line.repeat(3 * 1024 * 1024 / line.len() + 1);
    std::fs::write(dir.path().join("generated.txt"), &big).unwrap();
    std::fs::write(dir.path().join("other.txt"), "other\n").unwrap();
    std::fs::write(dir.path().join("kept"), "changed\n").unwrap();

    let answer = diff_with(serde_json::json!({ "path": dir.path(), "file": "generated.txt" })).await.unwrap();

    let files = files_of(&answer);
    assert_eq!(files.len(), 1, "answered with {} files", files.len());
    assert_eq!(files[0]["path"], "generated.txt");
    assert_eq!(files[0]["status"], "untracked");
    assert!(files[0]["omitted"].is_null(), "asked for by name, it is not left out");
    assert_eq!(files[0]["additions"], (big.len() / line.len()) as u64);
}

/// A tracked file asked for by name comes back as its change against HEAD.
#[tokio::test]
async fn a_tracked_file_can_be_asked_for_by_name() {
    let dir = a_repository();
    std::fs::write(dir.path().join("kept"), "changed\n").unwrap();
    std::fs::write(dir.path().join("other.txt"), "other\n").unwrap();

    let answer = diff_with(serde_json::json!({ "path": dir.path(), "file": "kept" })).await.unwrap();

    let files = files_of(&answer);
    assert_eq!(files.len(), 1, "answered with {} files", files.len());
    assert_eq!(files[0]["status"], "modified");
    assert_eq!(files[0]["additions"], 1);
    assert_eq!(files[0]["deletions"], 1);
}

/// Hundreds of conflicted files, settled in one request.
#[tokio::test]
async fn resolving_hundreds_of_conflicts_answers() {
    let dir = a_repository();
    let repo = dir.path();
    let names: Vec<String> = (0..700).map(|n| format!("c{n:03}.txt")).collect();
    for name in &names {
        std::fs::write(repo.join(name), "base\n").unwrap();
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-qm", "base"]);
    git(repo, &["checkout", "-qb", "theirs"]);
    for name in &names {
        std::fs::write(repo.join(name), "theirs\n").unwrap();
    }
    git(repo, &["commit", "-qam", "theirs"]);
    git(repo, &["checkout", "-q", "main"]);
    for name in &names {
        std::fs::write(repo.join(name), "ours\n").unwrap();
    }
    git(repo, &["commit", "-qam", "ours"]);
    let found = crate::routes::find_git().unwrap();
    let merged = std::process::Command::new(found).args(["merge", "-q", "theirs"]).current_dir(repo).output().unwrap();
    assert!(!merged.status.success(), "the merge conflicts");

    let request = serde_json::json!({ "path": repo, "files": names, "side": "theirs" });
    let answer = answer_of(resolve(GitJson(serde_json::from_value(request).unwrap())).await).await;

    answer.unwrap_or_else(|said| panic!("resolving was refused: {said}"));
    assert_eq!(git(repo, &["ls-files", "-u"]), "", "nothing is left unmerged");
    assert_eq!(std::fs::read_to_string(repo.join("c123.txt")).unwrap(), "theirs\n");
}

/// Hundreds of staged files, discarded in one request.
#[tokio::test]
async fn discarding_hundreds_of_staged_files_answers() {
    let dir = a_repository();
    let repo = dir.path();
    let names: Vec<String> = (0..700).map(|n| format!("s{n:03}.txt")).collect();
    for name in &names {
        std::fs::write(repo.join(name), "saved\n").unwrap();
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-qm", "saved"]);
    for name in &names {
        std::fs::write(repo.join(name), "changed\n").unwrap();
    }
    std::fs::write(repo.join("brand-new.txt"), "new\n").unwrap();
    git(repo, &["add", "-A"]);
    let mut named = names.clone();
    named.push("brand-new.txt".to_string());

    let request = serde_json::json!({ "path": repo, "files": named, "staged": true });
    let answer = answer_of(discard(GitJson(serde_json::from_value(request).unwrap())).await).await;

    answer.unwrap_or_else(|said| panic!("discarding was refused: {said}"));
    assert_eq!(std::fs::read_to_string(repo.join("s123.txt")).unwrap(), "saved\n");
    assert!(!repo.join("brand-new.txt").exists(), "the added file is gone");
    assert_eq!(git(repo, &["status", "--porcelain"]), "", "nothing is left changed");
}
