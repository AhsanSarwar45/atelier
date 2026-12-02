//! What the root helper runs on the machine: the package manager, the service
//! manager and a snapshot tool, each found on the root helper's own fixed path.
//!
//! Each action knows how to read the state it changes, so the root helper can
//! record how to put it back before it changes it.

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// The path a root helper looks for programs on when it is given none.
pub const SYSTEM_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// The longest one command may run. A package transaction can be slow; one
/// that has not finished in an hour is stuck.
const LONGEST: Duration = Duration::from_secs(60 * 60);

/// Where the root helper looks for the programs it runs, and nothing else.
///
/// What it runs gets the system path as well, after it: a package manager's
/// own scripts need the ordinary tools.
#[derive(Clone, Debug)]
pub struct Machine {
    pub path: Vec<PathBuf>,
}

/// What a command printed and whether it succeeded.
#[derive(Debug)]
pub struct Ran {
    pub ok: bool,
    pub out: String,
}

impl Machine {
    pub fn new(path: &str) -> Machine {
        Machine { path: std::env::split_paths(path).collect() }
    }

    pub fn find(&self, program: &str) -> Option<PathBuf> {
        if program.contains('/') {
            return None;
        }
        self.path.iter().map(|dir| dir.join(program)).find(|candidate| is_executable(candidate))
    }

    /// Run `program` with a clean environment, from `/`, without a terminal.
    pub fn run(&self, program: &str, args: &[String]) -> Result<Ran, String> {
        let found = self.find(program).ok_or_else(|| format!("{program} is not installed"))?;
        let mut inherited = self.path.clone();
        for dir in std::env::split_paths(SYSTEM_PATH) {
            if !inherited.contains(&dir) {
                inherited.push(dir);
            }
        }
        let joined = std::env::join_paths(&inherited).map_err(|e| e.to_string())?;
        let mut child = Command::new(found)
            .args(args)
            .env_clear()
            .env("PATH", joined)
            .env("LANG", "C.UTF-8")
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not run {program}: {e}"))?;
        let started = Instant::now();
        loop {
            if child.try_wait().map_err(|e| e.to_string())?.is_some() {
                break;
            }
            if started.elapsed() > LONGEST {
                let _ = child.kill();
                return Err(format!("{program} ran for an hour and was stopped"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        let mut out = String::from_utf8_lossy(&output.stdout).into_owned();
        out.push_str(&String::from_utf8_lossy(&output.stderr));
        if out.len() > 64 * 1024 {
            let cut = out.len() - 64 * 1024;
            let cut = (cut..out.len()).find(|i| out.is_char_boundary(*i)).unwrap_or(out.len());
            out = format!("…{}", &out[cut..]);
        }
        Ok(Ran { ok: output.status.success(), out })
    }

    fn words(&self, program: &str, args: &[&str]) -> Result<Ran, String> {
        self.run(program, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    pub fn packages(&self) -> Option<Packages> {
        PACKAGE_MANAGERS.iter().find(|m| self.find(m.program).is_some()).copied()
    }

    /// Which snapshot tool this machine has, if any.
    pub fn snapshot_tool(&self) -> Option<&'static str> {
        ["timeshift", "snapper", "tmutil"].into_iter().find(|tool| self.find(tool).is_some())
    }

    /// Take a snapshot to roll back to, with `label` as its description.
    pub fn snapshot(&self, label: &str) -> Result<(), String> {
        let tool = self.snapshot_tool().ok_or("this system has no snapshot tool")?;
        let comment = format!("Atelier: {label}");
        let ran = match tool {
            "timeshift" => self.words(tool, &["--create", "--comments", &comment, "--scripted"])?,
            "snapper" => self.words(tool, &["create", "--description", &comment])?,
            _ => self.words(tool, &["localsnapshot"])?,
        };
        if ran.ok { Ok(()) } else { Err(format!("{tool} could not take a snapshot: {}", ran.out.trim())) }
    }

    /// Whether `name` is installed, asked of the package manager.
    pub fn installed(&self, manager: Packages, name: &str) -> Result<bool, String> {
        let ran = match manager.program {
            "apt-get" => self.words("dpkg-query", &["-W", "-f=${Status}", name])
                .map(|r| Ran { ok: r.ok && r.out.contains("install ok installed"), out: r.out })?,
            "pacman" => self.words("pacman", &["-Q", name])?,
            _ => self.words("rpm", &["-q", name])?,
        };
        Ok(ran.ok)
    }

    pub fn package(&self, manager: Packages, verb: &str, names: &[String]) -> Result<Ran, String> {
        let words: &[&str] = match verb {
            "install" => manager.install,
            "reinstall" => manager.reinstall,
            "remove" => manager.remove,
            other => return Err(format!("{other} is not a package action")),
        };
        let args: Vec<String> = words.iter().map(|w| w.to_string()).chain(names.iter().cloned()).collect();
        self.run(manager.program, &args)
    }

    /// Whether a service is enabled, or running, for the action that changes it.
    pub fn service_state(&self, action: &str, name: &str) -> Result<Option<bool>, String> {
        let question = match action {
            "enable" | "disable" => "is-enabled",
            "start" | "stop" => "is-active",
            _ => return Ok(None),
        };
        let ran = self.words("systemctl", &[question, name])?;
        let said = ran.out.trim();
        Ok(Some(said == "enabled" || said == "active"))
    }

    pub fn service(&self, action: &str, name: &str) -> Result<Ran, String> {
        if self.find("systemctl").is_none() {
            return Err("services can only be changed where systemd runs them".into());
        }
        self.words("systemctl", &[action, name])
    }
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

/// A package manager and the words it takes for each action, answering yes
/// to its own questions, because nobody is at a terminal to.
#[derive(Clone, Copy, Debug)]
pub struct Packages {
    pub program: &'static str,
    pub install: &'static [&'static str],
    pub reinstall: &'static [&'static str],
    pub remove: &'static [&'static str],
}

pub const PACKAGE_MANAGERS: &[Packages] = &[
    Packages { program: "dnf", install: &["install", "-y"], reinstall: &["reinstall", "-y"], remove: &["remove", "-y"] },
    Packages { program: "apt-get", install: &["install", "-y"], reinstall: &["install", "--reinstall", "-y"], remove: &["remove", "-y"] },
    Packages { program: "pacman", install: &["-S", "--noconfirm", "--needed"], reinstall: &["-S", "--noconfirm"], remove: &["-R", "--noconfirm"] },
    Packages { program: "zypper", install: &["--non-interactive", "install"], reinstall: &["--non-interactive", "install", "--force"], remove: &["--non-interactive", "remove"] },
];

/// A package or service name the root helper will pass on: no leading dash, so
/// it can never be read as an option, and no spaces or slashes.
pub fn plain_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.len() <= 200
        && chars.all(|c| c.is_ascii_alphanumeric() || "._+:@-".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_could_be_an_option_or_a_path_is_not_plain() {
        assert!(plain_name("pipewire-pulseaudio"));
        assert!(plain_name("python3.12"));
        assert!(plain_name("getty@tty1"));
        for bad in ["-y", "--setopt=x", "a b", "../etc", "/usr/bin/x", ""] {
            assert!(!plain_name(bad), "{bad}");
        }
    }

    #[test]
    fn every_package_manager_answers_its_own_questions() {
        for manager in PACKAGE_MANAGERS {
            for words in [manager.install, manager.reinstall, manager.remove] {
                assert!(words.iter().any(|w| w.contains('y') || w.contains("confirm") || w.contains("non-interactive")), "{}", manager.program);
            }
        }
    }
}
