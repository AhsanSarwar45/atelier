//! The files a provider reads on this computer: its settings, and the files
//! that instruct its agents. An adapter names them; `workbench` reads, writes
//! and lists them.

use std::path::{Path, PathBuf};

/// Whose settings: an account's folder, or a project's.
#[derive(Clone, Copy, Debug)]
pub enum SettingsOf<'a> {
    Account(&'a Path),
    Project(&'a Path),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Json,
    Toml,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettingsFile {
    /// The id the settings page knows this file by.
    pub layer: &'static str,
    pub path: PathBuf,
    pub format: Format,
    /// `false` for a file only the computer's administrator changes.
    pub writable: bool,
}

/// The category whose files an agent reads as instructions.
pub const INSTRUCTIONS: &str = "instructions";

/// A folder the provider's agents read files of one kind from.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub at: At,
    /// What the files are, as the screen groups them. Categories are shown in
    /// the order the adapter first names them.
    pub category: &'static str,
    /// The folder below `at`, or "" for `at` itself.
    pub folder: &'static str,
    pub files: Files,
    /// A file the user can create here while there is none.
    pub create: Option<&'static str>,
    /// The provider reads it still, and has something newer for it.
    pub legacy: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum At {
    /// The account's own folder.
    Account,
    /// The user's home folder: the same files for every account.
    Home,
    Project,
    /// The project's folder, for a file that is kept out of the repository.
    ProjectLocal,
}

#[derive(Clone, Copy, Debug)]
pub enum Files {
    /// These files in the folder.
    Named(&'static [&'static str]),
    /// Files with these names, in the folder and every folder below it.
    Everywhere(&'static [&'static str]),
    /// Files whose names end like this, in the folder and every folder below
    /// it. Written in lower case; the names may be in any.
    Ending(&'static [&'static str]),
    /// Folders with a `SKILL.md`, each one skill.
    Skills,
}

impl Place {
    pub const fn new(at: At, category: &'static str, folder: &'static str, files: Files) -> Self {
        Self { at, category, folder, files, create: None, legacy: false }
    }

    pub const fn creates(self, name: &'static str) -> Self {
        Self { create: Some(name), ..self }
    }

    pub const fn legacy(self) -> Self {
        Self { legacy: true, ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_cli;
    use serde_json::Value;
    use std::collections::BTreeSet;

    fn ids<'a>(rows: &'a Value, key: &str) -> Vec<&'a str> {
        rows.as_array().unwrap().iter().map(|row| row[key].as_str().unwrap()).collect()
    }

    /// The screen draws what `pages` says and the server writes what `files`
    /// says, so the two must agree on every layer.
    #[test]
    fn every_settings_page_writes_to_the_files_of_its_provider() {
        for cli in provider_cli::all() {
            let Some(settings) = cli.settings().yes() else { continue };
            let id = cli.about().id;
            let pages: Value = serde_json::from_str(settings.pages()).unwrap_or_else(|error| panic!("{id}: {error}"));
            let folder = Path::new("/folder");
            let mut known = BTreeSet::new();
            for (scope, of) in [("account", SettingsOf::Account(folder)), ("project", SettingsOf::Project(folder))] {
                let files = settings.files(of);
                let writable: BTreeSet<_> = files.iter().filter(|file| file.writable).map(|file| file.layer).collect();
                assert_eq!(ids(&pages["writes"][scope], "layer").into_iter().collect::<BTreeSet<_>>(), writable, "{id}: {scope}");
                known.extend(files.iter().map(|file| file.layer));
            }
            assert_eq!(ids(&pages["layers"], "id").into_iter().collect::<BTreeSet<_>>(), known, "{id}: a layer without a file, or a file without a layer");

            let mut keys = BTreeSet::new();
            for group in pages["pages"].as_array().unwrap().iter().flat_map(|page| page["groups"].as_array().unwrap()) {
                for key in ids(&group["settings"], "key") {
                    assert!(key.split('.').all(|part| !part.is_empty()), "{id}: {key:?} cannot be written");
                    assert!(keys.insert(key.to_string()), "{id}: {key} is there twice");
                }
            }
            assert!(!keys.is_empty(), "{id}: no settings");
        }
    }

    #[test]
    fn a_file_the_user_can_create_is_one_that_is_then_listed() {
        for cli in provider_cli::all() {
            let Some(files) = cli.agent_files().yes() else { continue };
            for place in files.places() {
                let Some(name) = place.create else { continue };
                let listed = match place.files {
                    Files::Named(names) | Files::Everywhere(names) => names.contains(&name),
                    Files::Ending(ends) => ends.iter().any(|end| name.ends_with(end)),
                    Files::Skills => false,
                };
                assert!(listed, "{}: {name} in {place:?}", cli.about().id);
            }
        }
    }
}
