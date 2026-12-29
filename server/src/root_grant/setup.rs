//! `atelier sudo setup`: put the root helper in place, once, with a password.
//!
//! The root helper runs from its own root-owned copy of this program, so an agent
//! that can write to the user's files cannot swap the program root runs.
//! Setup ends with a setup code for the user's first passkey. Settings runs
//! setup through the system's password window (`pkexec`), already as root,
//! and takes the code from its JSON; from a terminal it is printed.

use std::{io::Write as _, process::Command};

/// Where setup installs the root-owned copy of this program that runs as the
/// root helper. Kept at this path so existing installs keep working.
pub const PROGRAM: &str = "/usr/local/libexec/atelier/atelier-root-helper"; // the root helper's program
/// The `atelier` subcommand the service runs: the root helper itself.
pub const SERVE: &str = "sudo serve";
pub const UNIT: &str = "/etc/systemd/system/atelier-sudo.service";

/// The service file: the root helper, as root, answering this user only, for the
/// names Atelier is opened at.
pub fn unit(uid: u32, rp_ids: &[String]) -> String {
    let names: String = rp_ids.iter().map(|id| format!(" --rp-id {id}")).collect();
    format!(
        "[Unit]\nDescription=Atelier root helper\nAfter=network.target\n\n\
         [Service]\nExecStart={PROGRAM} {SERVE} --owner-uid {uid}{names}\nRestart=on-failure\n\
         Environment=ATELIER_SUDO_SOCKET={socket}\n\n[Install]\nWantedBy=multi-user.target\n",
        socket = super::root_helper::SOCKET,
    )
}

/// The command that makes a setup code, as the user types it. sudo only
/// finds programs on its own path, so the root helper is named in full.
pub fn enroll_command() -> String {
    format!("sudo {PROGRAM} sudo enroll-code")
}

/// Every command setup runs, in order. The unit is written to `unit_file`
/// first and installed from there. Run as root (from the password window),
/// no step goes through sudo, which would wait at a prompt nobody sees, and
/// the code comes back as JSON.
pub fn plan(program: &str, unit_file: &str, as_root: bool) -> Vec<Vec<String>> {
    let steps: [&[&str]; 6] = [
        &["install", "-D", "-o", "root", "-g", "root", "-m", "0755", program, PROGRAM],
        &["install", "-o", "root", "-g", "root", "-m", "0644", unit_file, UNIT],
        &["systemctl", "daemon-reload"],
        &["systemctl", "enable", "--now", "atelier-sudo.service"],
        &["systemctl", "restart", "atelier-sudo.service"],
        if as_root { &[PROGRAM, "sudo", "enroll-code", "--json"] } else { &[PROGRAM, "sudo", "enroll-code"] },
    ];
    with_sudo(&steps, as_root)
}

/// Every command that removes root access, in order. The passkeys and the
/// record of grants stay, so enabling it again needs no new passkey.
pub fn removal(installed: bool, as_root: bool) -> Vec<Vec<String>> {
    let stop: &[&str] = &["systemctl", "disable", "--now", "atelier-sudo.service"];
    let rest: [&[&str]; 3] = [&["rm", "-f", UNIT], &["systemctl", "daemon-reload"], &["rm", "-f", PROGRAM]];
    // Without its unit file the service is already stopped, and systemctl fails.
    let steps: Vec<&[&str]> = installed.then_some(stop).into_iter().chain(rest).collect();
    with_sudo(&steps, as_root)
}

fn with_sudo(steps: &[&[&str]], as_root: bool) -> Vec<Vec<String>> {
    steps
        .iter()
        .map(|step| {
            let sudo = (!as_root).then_some("sudo");
            sudo.into_iter().chain(step.iter().copied()).map(str::to_string).collect()
        })
        .collect()
}

fn confirmed(yes: bool) -> Result<bool, String> {
    if yes {
        return Ok(true);
    }
    print!("Go ahead? [y/N] ");
    std::io::stdout().flush().ok();
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer).map_err(|e| e.to_string())?;
    let agreed = answer.trim().eq_ignore_ascii_case("y");
    if !agreed {
        println!("Nothing was changed.");
    }
    Ok(agreed)
}

fn run_step(step: &[String]) -> Result<(), String> {
    let status = Command::new(&step[0]).args(&step[1..]).stdout(std::process::Stdio::null()).status()
        .map_err(|e| format!("could not run {}: {e}", step[0]))?;
    if status.success() { Ok(()) } else { Err(format!("`{}` failed", step.join(" "))) }
}

/// Disables root access: the root helper is stopped and removed.
pub fn disable(yes: bool) -> Result<i32, String> {
    let as_root = unsafe { libc::geteuid() } == 0;
    let steps = removal(std::path::Path::new(UNIT).exists(), as_root);
    eprintln!("Disabling root access for Atelier. This runs{}:", if as_root { "" } else { ", with your password" });
    for step in &steps {
        eprintln!("  {}", step.join(" "));
    }
    if !confirmed(yes)? {
        return Ok(1);
    }
    // Kept with the record, an approval would work again once root access is
    // enabled again. A root helper that does not answer has none to end.
    let grants = super::call(serde_json::json!({ "op": "list" })).unwrap_or_default();
    for grant in grants["grants"].as_array().into_iter().flatten().filter(|grant| grant["state"] == "approved") {
        super::call(serde_json::json!({ "op": "revoke", "id": grant["id"] }))?;
    }
    steps.iter().try_for_each(|step| run_step(step))?;
    println!("Root access is disabled. Run `atelier sudo setup` to enable it again.");
    Ok(0)
}

/// The user root access is for. From the password window or sudo, that is
/// whoever asked, not root.
fn owner_uid() -> u32 {
    ["PKEXEC_UID", "SUDO_UID"]
        .iter()
        .find_map(|name| std::env::var(name).ok()?.parse().ok())
        .unwrap_or_else(|| unsafe { libc::getuid() })
}

/// The names a browser may open Atelier at here: this computer, and its
/// private network name when remote access is on.
fn rp_ids() -> Vec<String> {
    let mut ids = vec!["localhost".to_string()];
    if let Some(name) = crate::remote::on_the_tailnet().name {
        ids.push(name);
    }
    ids
}

/// Sets root access up. With `json` (how Settings runs it, as root) the steps
/// go to stderr and stdout carries only `{"code": …}` for the first passkey.
pub fn run(yes: bool, json: bool) -> Result<i32, String> {
    if !cfg!(target_os = "linux") || crate::routes::find_tool("systemctl", &[]).is_none() {
        return Err("root access needs Linux with systemd for now".into());
    }
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let as_root = unsafe { libc::geteuid() } == 0;
    let uid = owner_uid();
    let ids = rp_ids();
    let unit_file = std::env::temp_dir().join(format!("atelier-sudo-{uid}.service"));
    std::fs::write(&unit_file, unit(uid, &ids)).map_err(|e| e.to_string())?;
    let steps = plan(&program.display().to_string(), &unit_file.display().to_string(), as_root);
    eprintln!("Setting up root access for Atelier. This runs{}:", if as_root { "" } else { ", with your password" });
    for step in &steps {
        eprintln!("  {}", step.join(" "));
    }
    eprintln!("Passkeys will work at: {}", ids.join(", "));
    if !confirmed(yes)? {
        return Ok(1);
    }
    let (code_step, install) = steps.split_last().expect("setup has steps");
    for step in install {
        run_step(step)?;
    }
    let _ = std::fs::remove_file(unit_file);
    // The root helper was just restarted; give it a moment to open its socket.
    let mut tries = 0;
    let code = loop {
        let out = Command::new(&code_step[0]).args(&code_step[1..]).output().map_err(|e| format!("could not run {}: {e}", code_step[0]))?;
        if out.status.success() {
            break String::from_utf8_lossy(&out.stdout).into_owned();
        }
        tries += 1;
        if tries == 20 {
            return Err(format!("`{}` failed: {}", code_step.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    };
    print!("{code}");
    if !json {
        println!("Root access is set up. Run `atelier sudo setup` again after updating Atelier.");
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_root_helper_runs_from_a_root_owned_copy_and_answers_one_user() {
        let steps = plan("/home/me/.local/bin/atelier", "/tmp/unit", false);
        assert_eq!(steps[0][..2], ["sudo", "install"]);
        assert!(steps[0].contains(&"root".to_string()) && steps[0].last().unwrap() == PROGRAM);
        assert!(steps.iter().all(|s| s[0] == "sudo"));
        let unit = unit(1000, &["localhost".into(), "box.tail1.ts.net".into()]);
        assert!(unit.contains(&format!("ExecStart={PROGRAM} {SERVE} --owner-uid 1000 --rp-id localhost --rp-id box.tail1.ts.net")));
    }

    #[test]
    fn disabling_stops_the_service_before_its_files_are_removed_and_keeps_the_passkeys() {
        let steps = removal(true, true);
        assert_eq!(steps[0], ["systemctl", "disable", "--now", "atelier-sudo.service"]);
        assert!(steps.contains(&vec!["rm".into(), "-f".into(), UNIT.into()]));
        assert!(steps.contains(&vec!["rm".into(), "-f".into(), PROGRAM.into()]));
        assert!(steps.iter().flatten().all(|word| !word.contains(super::super::root_helper::STATE)));
        // Run again after it stopped half way: there is no service to stop.
        assert_eq!(removal(false, true)[0][0], "rm");
        assert!(removal(true, false).iter().all(|step| step[0] == "sudo"));
    }
}
