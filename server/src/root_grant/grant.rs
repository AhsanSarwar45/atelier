//! A grant: what an agent asked to do as root, and what it has done.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::system::plain_name;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Packages {
    #[serde(default)]
    pub install: Vec<String>,
    #[serde(default)]
    pub reinstall: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Service {
    pub name: String,
    pub actions: Vec<String>,
}

/// What a grant lets the agent do. Each list is exact: a package by name, a
/// service action by service, a file by its full path (or every file under a
/// folder whose path ends in `/`), a command by its program and every argument.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Items {
    #[serde(default)]
    pub packages: Packages,
    #[serde(default)]
    pub services: Vec<Service>,
    #[serde(default)]
    pub files: Vec<String>,
    /// Each one a program and its arguments, run as they are with no shell.
    /// Left out when empty, so the challenge of a grant without commands is
    /// what it was before grants could name them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<Vec<String>>,
}

pub const SERVICE_ACTIONS: &[&str] = &["start", "stop", "restart", "reload", "enable", "disable"];

impl Items {
    pub fn check(&self) -> Result<(), String> {
        let p = &self.packages;
        for name in p.install.iter().chain(&p.reinstall).chain(&p.remove) {
            if !plain_name(name) {
                return Err(format!("{name} is not a package name"));
            }
        }
        for service in &self.services {
            if !plain_name(&service.name) {
                return Err(format!("{} is not a service name", service.name));
            }
            if service.actions.is_empty() {
                return Err(format!("{} lists no actions", service.name));
            }
            if let Some(bad) = service.actions.iter().find(|a| !SERVICE_ACTIONS.contains(&a.as_str())) {
                return Err(format!("{bad} is not a service action: use {}", SERVICE_ACTIONS.join(", ")));
            }
        }
        for file in &self.files {
            super::root_helper::clean_path(file)?;
        }
        for command in &self.commands {
            let Some(program) = command.first() else {
                return Err("a command names no program".into());
            };
            if !plain_name(program) {
                return Err(format!("{program} is not a program name: name the program, then each argument on its own"));
            }
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        let p = &self.packages;
        p.install.is_empty() && p.reinstall.is_empty() && p.remove.is_empty() && self.services.is_empty() && self.files.is_empty()
            && self.commands.is_empty()
    }

    /// How many separate things it lists.
    pub fn count(&self) -> usize {
        let p = &self.packages;
        p.install.len() + p.reinstall.len() + p.remove.len()
            + self.services.iter().map(|s| s.actions.len()).sum::<usize>()
            + self.files.len()
            + self.commands.len()
    }

    pub fn merge(&mut self, more: &Items) {
        fn add(into: &mut Vec<String>, from: &[String]) {
            for item in from {
                if !into.contains(item) {
                    into.push(item.clone());
                }
            }
        }
        add(&mut self.packages.install, &more.packages.install);
        add(&mut self.packages.reinstall, &more.packages.reinstall);
        add(&mut self.packages.remove, &more.packages.remove);
        add(&mut self.files, &more.files);
        for command in &more.commands {
            if !self.commands.contains(command) {
                self.commands.push(command.clone());
            }
        }
        for service in &more.services {
            match self.services.iter_mut().find(|s| s.name == service.name) {
                Some(found) => add(&mut found.actions, &service.actions),
                None => self.services.push(service.clone()),
            }
        }
    }

    /// The items both lists hold: a narrowed grant keeps only what it was
    /// asked for to begin with.
    pub fn within(&self, keep: &Items) -> Items {
        let only = |mine: &[String], kept: &[String]| mine.iter().filter(|i| kept.contains(i)).cloned().collect::<Vec<_>>();
        Items {
            packages: Packages {
                install: only(&self.packages.install, &keep.packages.install),
                reinstall: only(&self.packages.reinstall, &keep.packages.reinstall),
                remove: only(&self.packages.remove, &keep.packages.remove),
            },
            services: self
                .services
                .iter()
                .filter_map(|s| {
                    let kept = keep.services.iter().find(|k| k.name == s.name)?;
                    let actions = only(&s.actions, &kept.actions);
                    (!actions.is_empty()).then(|| Service { name: s.name.clone(), actions })
                })
                .collect(),
            files: only(&self.files, &keep.files),
            commands: self.commands.iter().filter(|c| keep.commands.contains(c)).cloned().collect(),
        }
    }

    pub fn allows_package(&self, verb: &str, name: &str) -> bool {
        let list = match verb {
            "install" => &self.packages.install,
            "reinstall" => &self.packages.reinstall,
            "remove" => &self.packages.remove,
            _ => return false,
        };
        list.iter().any(|n| n == name)
    }

    pub fn allows_service(&self, action: &str, name: &str) -> bool {
        self.services.iter().any(|s| s.name == name && s.actions.iter().any(|a| a == action))
    }

    /// Only the exact program and arguments the grant names.
    pub fn allows_command(&self, command: &[String]) -> bool {
        self.commands.iter().any(|c| c == command)
    }

    pub fn allows_file(&self, path: &str) -> bool {
        self.files.iter().any(|f| f == path || (f.ends_with('/') && path.starts_with(f.as_str())))
    }
}

/// How to put back one change.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Undo {
    Package { verb: String, name: String },
    Service { action: String, name: String },
    /// Put the file's old content back from the copy kept in the root helper's state.
    Restore { path: String, copy: String, mode: u32 },
    Delete { path: String },
}

/// One thing the grant changed.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Change {
    pub kind: String,
    pub action: String,
    pub target: String,
    pub at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<Undo>,
}

/// Items added to an approved grant, waiting for their own approval.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Added {
    #[serde(flatten)]
    pub items: Items,
    pub challenge: String,
    pub nonce: String,
}

/// An approval the user gave that is still being carried out: the snapshot
/// a grant for any command takes before it starts.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    pub step: String,
    pub started_at: i64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Grant {
    pub id: String,
    pub title: String,
    pub why: String,
    pub minutes: u64,
    /// `listed`, or `anything` for any command.
    pub scope: String,
    /// `undo` for a listed grant; for `anything`, the snapshot tool or `none`.
    pub rollback: String,
    #[serde(flatten)]
    pub items: Items,
    /// `waiting`, `approved`, `denied`, `revoked`, `undone`. A grant past its
    /// time is still `approved` here and reads as `ended`.
    pub state: String,
    pub challenge: String,
    pub nonce: String,
    pub created_at: i64,
    #[serde(default)]
    pub approved_at: Option<i64>,
    #[serde(default)]
    pub ends_at: Option<i64>,
    #[serde(default)]
    pub added: Option<Added>,
    #[serde(default)]
    pub changes: Vec<Change>,
    /// Set while an approval is being carried out; the grant stays `waiting`.
    #[serde(default)]
    pub approval: Option<Approval>,
    /// Why the last approval did not go through, for the card to show.
    #[serde(default)]
    pub problem: Option<String>,
}

/// A fresh value nobody can guess, so two grants that list the same items
/// still have different challenges.
pub fn nonce() -> String {
    URL_SAFE_NO_PAD.encode(uuid::Uuid::new_v4().as_bytes())
}

/// The challenge the user's passkey signs: a digest of exactly what is
/// approved, so an approval cannot be moved to other items or another grant.
pub fn challenge(kind: &str, id: &str, nonce: &str, scope: &str, minutes: u64, items: &Items) -> String {
    let what = json!({ "kind": kind, "id": id, "nonce": nonce, "scope": scope, "minutes": minutes, "items": items });
    URL_SAFE_NO_PAD.encode(Sha256::digest(what.to_string().as_bytes()))
}

impl Grant {
    pub fn rechallenge(&mut self) {
        self.nonce = nonce();
        self.challenge = challenge("grant", &self.id, &self.nonce, &self.scope, self.minutes, &self.items);
    }

    /// The state as the user reads it, now.
    pub fn standing(&self, now: i64) -> &str {
        match self.state.as_str() {
            "approved" if self.ends_at.is_some_and(|end| now >= end) => "ended",
            "revoked" => "ended",
            other => other,
        }
    }

    pub fn running(&self, now: i64) -> bool {
        self.standing(now) == "approved"
    }

    /// What the card and `atelier sudo status` show.
    pub fn view(&self, now: i64) -> Value {
        let iso = |ms: Option<i64>| {
            ms.and_then(chrono::DateTime::from_timestamp_millis).map(|t| t.to_rfc3339())
        };
        json!({
            "id": self.id, "title": self.title, "why": self.why, "minutes": self.minutes,
            "scope": self.scope, "rollback": self.rollback, "state": self.standing(now),
            "revoked": self.state == "revoked",
            "challenge": self.challenge,
            "packages": self.items.packages, "services": self.items.services, "files": self.items.files,
            "commands": self.items.commands,
            "approval": self.approval.as_ref().map(|a| json!({ "step": a.step, "startedAt": iso(Some(a.started_at)) })),
            "problem": self.problem,
            "added": self.added.as_ref().map(|a| json!({
                "packages": a.items.packages, "services": a.items.services, "files": a.items.files,
                "commands": a.items.commands,
                "challenge": a.challenge, "count": a.items.count(),
            })),
            "endsAt": iso(self.ends_at),
            "changes": self.changes.iter().map(|c| json!({ "kind": c.kind, "action": c.action, "target": c.target, "undone": c.undo.is_none() && self.state == "undone" })).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(files: &[&str]) -> Items {
        Items { files: files.iter().map(|f| f.to_string()).collect(), ..Items::default() }
    }

    #[test]
    fn the_challenge_changes_with_anything_approved() {
        let base = challenge("grant", "g1", "n", "listed", 60, &items(&["/etc/a"]));
        assert_ne!(base, challenge("grant", "g2", "n", "listed", 60, &items(&["/etc/a"])));
        assert_ne!(base, challenge("grant", "g1", "m", "listed", 60, &items(&["/etc/a"])));
        assert_ne!(base, challenge("grant", "g1", "n", "anything", 60, &items(&["/etc/a"])));
        assert_ne!(base, challenge("grant", "g1", "n", "listed", 61, &items(&["/etc/a"])));
        assert_ne!(base, challenge("grant", "g1", "n", "listed", 60, &items(&["/etc/b"])));
        assert_ne!(base, challenge("extend", "g1", "n", "listed", 60, &items(&["/etc/a"])));
    }

    #[test]
    fn a_folder_entry_allows_the_files_under_it_and_a_file_entry_only_itself() {
        let listed = items(&["/etc/pipewire/", "/etc/hosts"]);
        assert!(listed.allows_file("/etc/pipewire/pipewire.conf"));
        assert!(listed.allows_file("/etc/hosts"));
        assert!(!listed.allows_file("/etc/hosts.allow"));
        assert!(!listed.allows_file("/etc/pipewire"));
    }

    #[test]
    fn narrowing_keeps_only_what_was_asked_for() {
        let asked = Items {
            packages: Packages { install: vec!["a".into(), "b".into()], ..Packages::default() },
            services: vec![Service { name: "s".into(), actions: vec!["restart".into()] }],
            files: vec!["/etc/x".into()],
            commands: vec![vec!["grub2-mkconfig".into()], vec!["reboot".into()]],
        };
        let keep = Items {
            packages: Packages { install: vec!["b".into(), "extra".into()], ..Packages::default() },
            services: vec![],
            files: vec!["/etc/x".into(), "/etc/sudoers".into()],
            commands: vec![vec!["reboot".into()], vec!["sh".into()]],
        };
        let kept = asked.within(&keep);
        assert_eq!(kept.packages.install, vec!["b".to_string()]);
        assert!(kept.services.is_empty());
        assert_eq!(kept.files, vec!["/etc/x".to_string()]);
        assert_eq!(kept.commands, vec![vec!["reboot".to_string()]]);
    }
}
