//! A Git panel left open on a folder that is not a repository costs nothing
//! while nothing happens there.
//!
//! The watch waits for a repository to appear in such a folder. It asked git
//! every second whenever the folder held a `.git` at all, and an empty or
//! broken `.git` is not a repository, so it asked forever: sixty git
//! processes a minute from one window on a home folder. Run each case on its
//! own (`--exact`): the count of launches is the whole process's.
use super::*;
use crate::launch::{launched, Purpose};

/// A folder where the watch will take it: the routes refuse anything outside
/// the home directory.
fn under_home() -> tempfile::TempDir {
    let home = directories::UserDirs::new().unwrap().home_dir().to_path_buf();
    tempfile::Builder::new().prefix(".atelier-git-idle-").tempdir_in(home).unwrap()
}

#[tokio::test]
async fn a_broken_git_folder_is_not_asked_about_again_and_again() {
    let held = under_home();
    std::fs::create_dir(held.path().join(".git")).unwrap();

    let before = launched(Purpose::Git);
    let (tx, rx) = mpsc::channel::<Tagged>(16);
    let watching = tokio::spawn(watch_repo(held.path().to_path_buf(), tx, Some("git")));
    tokio::time::sleep(Duration::from_secs(4)).await;
    let started = launched(Purpose::Git) - before;

    drop(rx);
    let _ = tokio::time::timeout(Duration::from_secs(10), watching).await;
    println!("git was started {started} times in 4 s for a folder with a broken .git");
    assert!(
        started <= 1,
        "git was started {started} times in 4 s for a folder with a broken .git; nothing in it changed"
    );
}

#[tokio::test]
async fn a_repository_made_in_a_watched_folder_is_still_noticed() {
    let held = under_home();
    std::fs::create_dir(held.path().join(".git")).unwrap();

    let (tx, mut rx) = mpsc::channel::<Tagged>(16);
    let watching = tokio::spawn(watch_repo(held.path().to_path_buf(), tx, Some("git")));
    tokio::time::sleep(Duration::from_secs(2)).await;
    let made = std::process::Command::new("git")
        .args(["init", "-b", "main", "."])
        .current_dir(held.path())
        .output()
        .expect("git is on the path");
    assert!(made.status.success(), "git init failed");

    let heard = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.ok().flatten().map(|said| said.data);
    assert_eq!(
        heard.as_deref(),
        Some("{\"kind\":\"changed\"}"),
        "a repository made in the folder was never noticed"
    );
    drop(rx);
    let _ = tokio::time::timeout(Duration::from_secs(10), watching).await;
}
