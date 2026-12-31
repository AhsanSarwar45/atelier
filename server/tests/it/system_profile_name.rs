//! A provider's system account can be named by the user; it keeps its id,
//! its boot-time folder and its system mark.

use std::path::Path;

use atelier::provider_cli::SystemFolders;
use atelier::workbench::profiles::{Profiles, SYSTEM};
use tempfile::tempdir;

fn profiles(root: &Path) -> Profiles {
    Profiles::new(
        root.join("profiles"),
        SystemFolders::from([("claude", root.join("system-claude")), ("codex", root.join("system-codex"))]),
    )
}

#[test]
fn a_system_account_is_renamed_and_keeps_its_id_and_mark() {
    let root = tempdir().unwrap();
    let books = profiles(root.path());
    let renamed = books.rename("claude", SYSTEM, "Work").unwrap();
    assert_eq!(renamed.id, SYSTEM);
    assert!(renamed.system);
    assert_eq!(renamed.name, "Work");

    let listed = books.list("claude");
    assert_eq!(listed[0].id, SYSTEM);
    assert!(listed[0].system);
    assert_eq!(listed[0].name, "Work");
    assert_eq!(books.list("codex")[0].name, "System", "another provider keeps its own system account name");
}

#[test]
fn a_system_account_name_is_kept_for_the_next_start() {
    let root = tempdir().unwrap();
    profiles(root.path()).rename("claude", SYSTEM, "Personal").unwrap();
    let again = profiles(root.path()).list("claude");
    assert_eq!(again[0].id, SYSTEM);
    assert_eq!(again[0].name, "Personal");
}

#[test]
fn a_system_account_cannot_be_deleted_after_being_renamed() {
    let root = tempdir().unwrap();
    let books = profiles(root.path());
    books.rename("claude", SYSTEM, "Work").unwrap();
    assert!(books.delete("claude", SYSTEM).is_err());
    assert_eq!(books.list("claude")[0].name, "Work");
}

#[test]
fn a_system_account_name_cannot_duplicate_another_account() {
    let root = tempdir().unwrap();
    let books = profiles(root.path());
    books.create("claude", "Work").unwrap();
    assert!(books.rename("claude", SYSTEM, "work").is_err());
    assert_eq!(books.list("claude")[0].name, "System");
}
