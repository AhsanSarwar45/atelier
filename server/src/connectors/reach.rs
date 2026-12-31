//! Which accounts have a connector, and in which of their projects.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::workbench::profiles::SYSTEM;

/// An account of a provider. A provider without accounts has the system one.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub provider: String,
    pub profile_id: String,
}

impl Account {
    pub fn new(provider: &str, profile: Option<&str>) -> Self {
        Self { provider: provider.into(), profile_id: profile.filter(|id| !id.is_empty()).unwrap_or(SYSTEM).into() }
    }

    fn key(&self) -> String {
        format!("{}/{}", self.provider, self.profile_id)
    }

    fn of_key(key: &str) -> Option<Self> {
        let (provider, profile) = key.split_once('/')?;
        Some(Self::new(provider, Some(profile)))
    }
}

/// A project, by its id and its folder: a project that was removed and added
/// again has another id.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Project {
    pub id: String,
    #[serde(default)]
    pub path: String,
}

impl Project {
    pub fn is(&self, other: &Self) -> bool {
        (!self.id.is_empty() && self.id == other.id) || (!self.path.is_empty() && self.path == other.path)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Projects {
    /// Every project but these, with those added later.
    AllBut(Vec<Project>),
    Only(Vec<Project>),
}

impl Projects {
    pub fn all() -> Self {
        Self::AllBut(Vec::new())
    }

    pub fn has(&self, project: &Project) -> bool {
        match self {
            Self::AllBut(without) => !without.iter().any(|one| one.is(project)),
            Self::Only(with) => with.iter().any(|one| one.is(project)),
        }
    }

    fn set(&mut self, project: &Project, on: bool) {
        let lists_those_with_it = matches!(self, Self::Only(_));
        let (Self::AllBut(listed) | Self::Only(listed)) = self;
        listed.retain(|one| !one.is(project));
        if on == lists_those_with_it {
            listed.push(project.clone());
        }
    }
}

/// The accounts that have a connector. An account with no entry was added
/// after the list was made, and follows `new_accounts`.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Reach {
    accounts: BTreeMap<String, Option<Projects>>,
    pub new_accounts: bool,
}

impl Reach {
    /// Every account, now and later, in every project.
    pub fn everyone() -> Self {
        Self { accounts: BTreeMap::new(), new_accounts: true }
    }

    /// These accounts, and no other of `known`.
    pub fn of(given: Vec<(Account, Projects)>, new_accounts: bool, known: &[Account]) -> Self {
        let mut accounts: BTreeMap<String, Option<Projects>> = known.iter().map(|account| (account.key(), None)).collect();
        accounts.extend(given.into_iter().map(|(account, projects)| (account.key(), Some(projects))));
        Self { accounts, new_accounts }
    }

    /// The projects `account` has it in, or none when it does not have it.
    pub fn projects(&self, account: &Account) -> Option<Projects> {
        match self.accounts.get(&account.key()) {
            Some(projects) => projects.clone(),
            None => self.new_accounts.then(Projects::all),
        }
    }

    pub fn has(&self, account: &Account, project: &Project) -> bool {
        self.projects(account).is_some_and(|projects| projects.has(project))
    }

    pub fn set_account(&mut self, account: &Account, projects: Option<Projects>) {
        self.accounts.insert(account.key(), projects);
    }

    /// Give or take one project, for `only` or for every account that has the
    /// connector. Given to nobody yet, it goes to every account of `known`.
    pub fn set_project(&mut self, project: &Project, on: bool, only: Option<&Account>, known: &[Account]) {
        let having: Vec<&Account> = known.iter().filter(|account| self.projects(account).is_some()).collect();
        let these: Vec<&Account> = match only {
            Some(account) => vec![account],
            None if having.is_empty() && on => known.iter().collect(),
            None => having,
        };
        for account in these {
            match self.projects(account) {
                Some(mut projects) => {
                    projects.set(project, on);
                    self.set_account(account, Some(projects));
                }
                None if on => self.set_account(account, Some(Projects::Only(vec![project.clone()]))),
                None => {}
            }
        }
    }

    /// What an account added later gets. Those of `known` keep what they have.
    pub fn set_new_accounts(&mut self, on: bool, known: &[Account]) {
        for account in known {
            let now = self.projects(account);
            self.set_account(account, now);
        }
        self.new_accounts = on;
    }

    /// Give it to each account of `these` that has it nowhere yet.
    pub fn give(&mut self, these: Vec<(Account, Projects)>) {
        for (account, projects) in these {
            if self.projects(&account).is_none() {
                self.set_account(&account, Some(projects));
            }
        }
    }

    /// Forget an account that was removed, so that a new one with its id
    /// starts as a new one does.
    pub fn forget(&mut self, account: &Account) -> bool {
        self.accounts.remove(&account.key()).is_some()
    }

    /// The accounts with an entry that has it, whether they still exist or not.
    pub fn named(&self) -> impl Iterator<Item = Account> + '_ {
        self.accounts.iter().filter(|(_, projects)| projects.is_some()).filter_map(|(key, _)| Account::of_key(key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(provider: &str) -> Account {
        Account::new(provider, None)
    }

    fn project(id: &str) -> Project {
        Project { id: id.into(), path: format!("/dev/{id}") }
    }

    #[test]
    fn one_account_loses_one_project_and_the_others_keep_it() {
        let known = [account("a"), account("b")];
        let mut reach = Reach::everyone();
        reach.set_project(&project("web"), false, Some(&known[0]), &known);
        assert!(!reach.has(&known[0], &project("web")));
        assert!(reach.has(&known[0], &project("api")));
        assert!(reach.has(&known[1], &project("web")));
        // An account that does not have it gets it in that project alone.
        reach.set_account(&known[1], None);
        reach.set_project(&project("web"), true, Some(&known[1]), &known);
        assert!(reach.has(&known[1], &project("web")));
        assert!(!reach.has(&known[1], &project("api")));
    }

    #[test]
    fn a_later_account_follows_the_new_accounts_row() {
        let known = [account("a")];
        let mut reach = Reach::of(vec![(account("a"), Projects::all())], false, &known);
        let later = account("later");
        assert!(!reach.has(&later, &project("web")));
        reach.set_new_accounts(true, &known);
        assert!(reach.has(&later, &project("web")));
    }
}
