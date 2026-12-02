//! Turning root access on without a terminal.
//!
//! Settings runs setup, and makes setup codes, through the desktop's own
//! password prompt (pkexec), so the owner never types a command. Run that way,
//! setup is already root and must not call sudo, which would wait at a
//! password prompt nobody sees. Where a command is still shown, it must be one
//! sudo can find: sudo does not search the owner's own folders.

use atelier::root_grant::setup;

#[test]
fn setup_run_as_root_does_each_step_itself() {
    let steps = setup::plan("/home/me/.local/bin/atelier", "/tmp/unit", true);
    assert!(!steps.is_empty());
    for step in &steps {
        assert_ne!(step[0], "sudo", "as root, `{}` must not go through sudo", step.join(" "));
    }
    let last = steps.last().unwrap();
    assert!(last.ends_with(&["enroll-code".to_string(), "--json".to_string()]), "setup ends by handing back a code: {last:?}");
}

#[test]
fn setup_run_as_the_owner_asks_sudo_for_each_step() {
    for step in setup::plan("/home/me/.local/bin/atelier", "/tmp/unit", false) {
        assert_eq!(step[0], "sudo", "{}", step.join(" "));
    }
}

#[test]
fn the_setup_code_command_is_one_sudo_can_find() {
    let command = setup::enroll_command();
    let words: Vec<&str> = command.split_whitespace().collect();
    assert_eq!(words.first(), Some(&"sudo"), "{command}");
    assert!(words.get(1).is_some_and(|program| program.starts_with('/')), "sudo only finds programs on its own path, so name it in full: {command}");
    assert!(command.ends_with("sudo enroll-code"), "{command}");
}
