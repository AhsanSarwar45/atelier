//! `atelier sudo setup`: put the root helper in place, once, with a password.
//!
//! The helper runs from its own root-owned copy of this program, so an agent
//! that can write to the owner's files cannot swap the program root runs.
//! Setup ends by printing a setup code, which the owner types into Settings to
//! trust their first passkey.

use std::{io::Write as _, process::Command};

pub const PROGRAM: &str = "/usr/local/libexec/atelier/atelier-root-helper";
pub const UNIT: &str = "/etc/systemd/system/atelier-sudo.service";

/// The service file: the helper, as root, answering this user only, for the
/// names Atelier is opened at.
pub fn unit(uid: u32, rp_ids: &[String]) -> String {
    let names: String = rp_ids.iter().map(|id| format!(" --rp-id {id}")).collect();
    format!(
        "[Unit]\nDescription=Atelier root access helper\nAfter=network.target\n\n\
         [Service]\nExecStart={PROGRAM} sudo helper --owner-uid {uid}{names}\nRestart=on-failure\n\
         Environment=ATELIER_SUDO_SOCKET={socket}\n\n[Install]\nWantedBy=multi-user.target\n",
        socket = super::helper::SOCKET,
    )
}

/// Every command setup runs, in order. The unit is written to `unit_file`
/// first, by this user, and installed from there.
pub fn plan(program: &str, unit_file: &str) -> Vec<Vec<String>> {
    let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    vec![
        words(&["sudo", "install", "-D", "-o", "root", "-g", "root", "-m", "0755", program, PROGRAM]),
        words(&["sudo", "install", "-o", "root", "-g", "root", "-m", "0644", unit_file, UNIT]),
        words(&["sudo", "systemctl", "daemon-reload"]),
        words(&["sudo", "systemctl", "enable", "--now", "atelier-sudo.service"]),
        words(&["sudo", "systemctl", "restart", "atelier-sudo.service"]),
        words(&["sudo", PROGRAM, "sudo", "enroll-code"]),
    ]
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

pub fn run(yes: bool) -> Result<i32, String> {
    if !cfg!(target_os = "linux") || crate::routes::find_tool("systemctl", &[]).is_none() {
        return Err("root access needs Linux with systemd for now".into());
    }
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let uid = unsafe { libc::getuid() };
    let ids = rp_ids();
    let unit_file = std::env::temp_dir().join(format!("atelier-sudo-{uid}.service"));
    std::fs::write(&unit_file, unit(uid, &ids)).map_err(|e| e.to_string())?;
    let steps = plan(&program.display().to_string(), &unit_file.display().to_string());
    println!("Setting up root access for Atelier. This runs, with your password:");
    for step in &steps {
        println!("  {}", step.join(" "));
    }
    println!("Passkeys will work at: {}", ids.join(", "));
    if !yes {
        print!("Go ahead? [y/N] ");
        std::io::stdout().flush().ok();
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer).map_err(|e| e.to_string())?;
        if !answer.trim().eq_ignore_ascii_case("y") {
            println!("Nothing was changed.");
            return Ok(1);
        }
    }
    for step in &steps {
        let status = Command::new(&step[0]).args(&step[1..]).status().map_err(|e| format!("could not run {}: {e}", step[0]))?;
        if !status.success() {
            return Err(format!("`{}` failed", step.join(" ")));
        }
    }
    let _ = std::fs::remove_file(unit_file);
    println!("Root access is set up. Run `atelier sudo setup` again after updating Atelier.");
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helper_runs_from_a_root_owned_copy_and_answers_one_user() {
        let steps = plan("/home/me/.local/bin/atelier", "/tmp/unit");
        assert_eq!(steps[0][..2], ["sudo", "install"]);
        assert!(steps[0].contains(&"root".to_string()) && steps[0].last().unwrap() == PROGRAM);
        assert!(steps.iter().all(|s| s[0] == "sudo"));
        let unit = unit(1000, &["localhost".into(), "box.tail1.ts.net".into()]);
        assert!(unit.contains(&format!("ExecStart={PROGRAM} sudo helper --owner-uid 1000 --rp-id localhost --rp-id box.tail1.ts.net")));
    }
}
