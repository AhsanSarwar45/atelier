//! Listing, reading and changing the files that instruct agents. Which files
//! those are is the adapters' to say (`provider_cli::files`); nothing else on
//! the computer can be reached from here.

use base64::Engine;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use super::provider_defaults::atomic_write;
use super::provider_settings::backup_of;
use crate::provider_cli::files::{At, Files, Place};

const MAX_FILES: usize = 2_000;
const MAX_READ: u64 = 2 * 1024 * 1024;
/// The largest file a write accepts; the same limit a read shows whole.
const MAX_WRITE: usize = 2 * 1024 * 1024;
const SKIP: &[&str] = &[".git", "node_modules", ".next", "target", "dist", "build"];
/// The file that makes a folder a skill.
const SKILL: &str = "SKILL.md";
const NOT_LISTED: &str = "That file is not part of the discovered agent configuration";

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scope {
    Personal,
    Project,
    ProjectLocal,
}

impl Scope {
    fn wire(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Project => "project",
            Self::ProjectLocal => "project-local",
        }
    }
}

impl From<At> for Scope {
    fn from(at: At) -> Self {
        match at {
            At::Account | At::Home => Self::Personal,
            At::Project => Self::Project,
            At::ProjectLocal => Self::ProjectLocal,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentFile {
    pub id: String,
    pub provider: &'static str,
    pub scope: Scope,
    pub category: &'static str,
    pub name: String,
    pub path: PathBuf,
    pub relative_path: PathBuf,
    pub format: &'static str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub legacy: bool,
    /// Every account of the provider has this file. The others are in the
    /// chosen account's folder, so another account has files of its own.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
    pub size: u64,
    pub modified_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symlink_target: Option<PathBuf>,
}

/// A file that is not there yet and can be created in the app.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Creatable {
    pub provider: &'static str,
    pub scope: Scope,
    pub category: &'static str,
    pub name: String,
    pub path: PathBuf,
    pub format: &'static str,
}

/// One provider, and the account whose files are looked at.
#[derive(Clone, Debug)]
pub struct Reader {
    pub provider: &'static str,
    /// None for a provider without accounts.
    pub account: Option<PathBuf>,
    pub places: &'static [Place],
}

/// Everywhere a request may look: some providers' places, in the user's home
/// folder and in a project, or in no project.
#[derive(Clone, Debug)]
pub struct AgentFiles<'a> {
    pub home: &'a Path,
    pub project: Option<&'a Path>,
    pub readers: Vec<Reader>,
}

/// One place on this computer.
struct Location {
    provider: &'static str,
    place: Place,
    root: PathBuf,
    /// A file is only deleted inside this folder.
    bounds: PathBuf,
}

impl Location {
    fn files(&self) -> Vec<PathBuf> {
        match self.place.files {
            Files::Named(names) => names.iter().map(|name| self.root.join(name)).filter(|path| path.is_file()).collect(),
            Files::Everywhere(names) => below(&self.root, |_| true)
                .into_iter()
                .filter(|path| path.file_name().is_some_and(|name| names.iter().any(|wanted| name == *wanted)))
                .collect(),
            Files::Ending(ends) => below(&self.root, |name| {
                let name = name.to_lowercase();
                ends.iter().any(|end| name.len() > end.len() && name.ends_with(end))
            }),
            Files::Skills => skills(&self.root),
        }
    }

    fn scope(&self) -> Scope {
        self.place.at.into()
    }
}

fn format_of(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_lowercase()
        .as_str()
    {
        "md" => "markdown",
        "json" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        _ => "text",
    }
}

/// The files in a folder and every folder below it whose names are wanted.
fn below(root: &Path, wanted: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    fn visit(dir: &Path, wanted: &impl Fn(&str) -> bool, visited: &mut HashSet<PathBuf>, out: &mut Vec<PathBuf>) {
        if out.len() >= MAX_FILES {
            return;
        }
        let Ok(real) = fs::canonicalize(dir) else {
            return;
        };
        if !visited.insert(real) {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if SKIP.contains(&name.as_ref()) {
                continue;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() || (kind.is_symlink() && path.is_dir()) {
                visit(&path, wanted, visited, out);
            } else if (kind.is_file() || (kind.is_symlink() && path.is_file())) && wanted(&name) {
                out.push(path);
            }
            if out.len() >= MAX_FILES {
                break;
            }
        }
    }
    let mut out = Vec::new();
    visit(root, &wanted, &mut HashSet::new(), &mut out);
    out
}

/// The directory a marketplace sync owns. Everything under it is rewritten
/// wholesale by the next sync, so it holds nothing a person edits here.
const SYNCED: &str = "synced";

/// One row per skill rather than one per file inside it.
///
/// A skill is a directory containing a `SKILL.md`; its references, scripts,
/// licence and manifest belong to that skill and are not separate things to
/// edit. Walking every file instead turned one machine's skills into two
/// hundred rows, most of them named `SKILL.md` or `__init__.py` (bw-xnvs.1).
fn skills(root: &Path) -> Vec<PathBuf> {
    fn visit(dir: &Path, visited: &mut HashSet<PathBuf>, out: &mut Vec<PathBuf>) {
        if out.len() >= MAX_FILES {
            return;
        }
        let Ok(real) = fs::canonicalize(dir) else {
            return;
        };
        if !visited.insert(real) {
            return;
        }
        let manifest = dir.join(SKILL);
        if manifest.is_file() {
            out.push(manifest);
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut children: Vec<PathBuf> = entries
            .flatten()
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                !name.starts_with('.') && name != SYNCED && !SKIP.contains(&name.as_ref())
            })
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        children.sort();
        for child in children {
            visit(&child, visited, out);
            if out.len() >= MAX_FILES {
                return;
            }
        }
    }
    let mut out = Vec::new();
    visit(root, &mut HashSet::new(), &mut out);
    out
}

impl AgentFiles<'_> {
    fn locations(&self) -> Vec<Location> {
        let project = self.project.map(|project| fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf()));
        let mut all = Vec::new();
        for reader in &self.readers {
            for place in reader.places {
                let at = match place.at {
                    At::Account => reader.account.as_deref(),
                    At::Home => Some(self.home),
                    At::Project | At::ProjectLocal => project.as_deref(),
                };
                let Some(at) = at else { continue };
                // The rest of the home folder is not the provider's.
                let bounds = match (place.at, Path::new(place.folder).components().next()) {
                    (At::Home, Some(first)) => at.join(first),
                    _ => at.to_path_buf(),
                };
                let root = if place.folder.is_empty() { at.to_path_buf() } else { at.join(place.folder) };
                all.push(Location { provider: reader.provider, place: *place, root, bounds });
            }
        }
        all
    }

    pub fn list(&self) -> Vec<AgentFile> {
        let mut seen = HashSet::new();
        let mut files = Vec::new();
        for location in self.locations() {
            let scope = location.scope();
            // A skill is named and placed by its folder, not by the
            // `SKILL.md` every one of them holds (bw-xnvs.1).
            let by_folder = matches!(location.place.files, Files::Skills);
            for path in location.files() {
                if !seen.insert((location.provider, scope, path.clone())) {
                    continue;
                }
                let Ok(meta) = fs::metadata(&path) else {
                    continue;
                };
                let link = fs::symlink_metadata(&path).ok().is_some_and(|m| m.file_type().is_symlink());
                let raw_id = format!("{}\0{}\0{}", location.provider, scope.wire(), path.display());
                let named = if by_folder { path.parent().unwrap_or(&path) } else { &path };
                files.push(AgentFile {
                    id: base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw_id),
                    provider: location.provider,
                    scope,
                    category: location.place.category,
                    name: named.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                    relative_path: named.strip_prefix(&location.root).unwrap_or(named).to_path_buf(),
                    format: format_of(&path),
                    legacy: location.place.legacy,
                    shared: location.place.at == At::Home,
                    size: meta.len(),
                    modified_at: DateTime::<Utc>::from(meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH))
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                    symlink_target: link.then(|| fs::canonicalize(&path).unwrap_or_else(|_| path.clone())),
                    path,
                });
            }
        }
        files.sort_by_cached_key(|file| {
            let reader = self.readers.iter().position(|reader| reader.provider == file.provider);
            let category = reader.and_then(|at| self.readers[at].places.iter().position(|place| place.category == file.category));
            (reader, file.scope, category, file.relative_path.clone())
        });
        files
    }

    /// The files that could be here and are not yet.
    pub fn creatable(&self) -> Vec<Creatable> {
        self.locations()
            .into_iter()
            .filter_map(|location| {
                let name = location.place.create?;
                let path = location.root.join(name);
                (!path.exists()).then(|| Creatable {
                    provider: location.provider,
                    scope: location.scope(),
                    category: location.place.category,
                    name: name.into(),
                    format: format_of(&path),
                    path,
                })
            })
            .collect()
    }

    pub fn read(&self, path: &Path) -> Result<(String, bool), String> {
        let wanted = fs::canonicalize(path).map_err(|e| e.to_string())?;
        let allowed = self.list().into_iter().any(|file| fs::canonicalize(file.path).ok().as_ref() == Some(&wanted));
        if !allowed {
            return Err(NOT_LISTED.into());
        }
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let truncated = bytes.len() as u64 > MAX_READ;
        Ok((String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_READ as usize)]).into_owned(), truncated))
    }

    /// Delete only the exact listed file, of the project when one is chosen
    /// and the user's own otherwise. In particular, never turn a listed
    /// symlink into authority to delete its target.
    pub fn delete(&self, path: &Path) -> Result<(), String> {
        let refused = "That file is not part of the selected agent configuration";
        if !is_plain(path) {
            return Err(refused.into());
        }
        let location = self
            .locations()
            .into_iter()
            .find(|location| {
                (self.project.is_some() == (location.scope() != Scope::Personal)) && location.files().iter().any(|listed| listed == path)
            })
            .ok_or(refused)?;
        // Reject a directory symlink escaping the allowed root. remove_file unlinks
        // a final symlink itself, but follows symlinks in its parent components.
        let root = fs::canonicalize(location.bounds).map_err(|e| e.to_string())?;
        let parent = fs::canonicalize(path.parent().ok_or(refused)?).map_err(|e| e.to_string())?;
        if !parent.starts_with(root) {
            return Err("Cannot delete through a directory link outside the agent configuration".into());
        }
        let kind = fs::symlink_metadata(path).map_err(|e| e.to_string())?.file_type();
        if !kind.is_file() && !kind.is_symlink() {
            return Err("Only individual files can be deleted".into());
        }
        fs::remove_file(path).map_err(|e| e.to_string())
    }

    /// Replace one listed file, or create one of the [`creatable`] ones,
    /// keeping the previous contents beside it as `.bak`. Every other file is
    /// refused.
    ///
    /// [`creatable`]: Self::creatable
    pub fn write(&self, path: &Path, content: &str) -> Result<u64, String> {
        if content.len() > MAX_WRITE {
            return Err("That file is over 2 MiB, which is more than this editor saves".into());
        }
        let allowed = is_plain(path)
            && (self.list().iter().any(|file| same_file(&file.path, path)) || self.creatable().iter().any(|file| same_file(&file.path, path)));
        if !allowed {
            return Err(NOT_LISTED.into());
        }
        if path.is_file() {
            fs::copy(path, backup_of(path)).map_err(|error| format!("{} could not be backed up: {error}", path.display()))?;
        }
        atomic_write(path, content.as_bytes())?;
        Ok(content.len() as u64)
    }
}

/// An absolute path that goes nowhere but down.
fn is_plain(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|part| matches!(part, Component::ParentDir | Component::CurDir))
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || match (fs::canonicalize(a), fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A provider with one place of each kind.
    static PLACES: &[Place] = &[
        Place::new(At::Account, "instructions", "", Files::Named(&["RULES.md"])).creates("RULES.md"),
        Place::new(At::Project, "instructions", "", Files::Everywhere(&["RULES.md"])).creates("RULES.md"),
        Place::new(At::ProjectLocal, "settings", ".made-up", Files::Named(&["local.json"])).creates("local.json"),
        Place::new(At::Project, "agents", ".made-up/agents", Files::Ending(&[".toml"])),
        Place::new(At::Account, "commands", "commands", Files::Ending(&[".md"])).legacy(),
        Place::new(At::Account, "skills", "skills", Files::Skills),
        Place::new(At::Home, "skills", ".everyone/skills", Files::Skills),
    ];

    fn made_up<'a>(home: &'a Path, project: Option<&'a Path>, account: &Path) -> AgentFiles<'a> {
        AgentFiles { home, project, readers: vec![Reader { provider: "made-up", account: Some(account.to_path_buf()), places: PLACES }] }
    }

    fn put(path: PathBuf, text: &str) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn deletion_is_exact_and_scoped_to_account_and_project() {
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let (first, second) = (home.path().join("first"), home.path().join("second"));
        let personal = put(first.join("RULES.md"), "keep");
        let work = put(second.join("RULES.md"), "keep");
        let local = put(project.path().join("RULES.md"), "keep");
        let arbitrary = put(project.path().join("secret.txt"), "keep");
        let on = |account: &Path| made_up(home.path(), None, account);
        let in_project = || made_up(home.path(), Some(project.path()), &first);
        assert!(on(&second).delete(&personal).is_err());
        assert!(in_project().delete(&personal).is_err());
        assert!(on(&first).delete(&local).is_err());
        assert!(in_project().delete(&arbitrary).is_err());
        assert!(in_project().delete(project.path()).is_err());
        on(&second).delete(&work).unwrap();
        in_project().delete(&local).unwrap();
        assert!(!work.exists());
        assert!(!local.exists());
        assert!(personal.exists());
        assert!(arbitrary.exists());
        assert!(in_project().delete(&local).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn deletion_unlinks_final_symlinks_but_refuses_escaped_parent_links() {
        use std::os::unix::fs::symlink;
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let account = home.path().join("account");
        let target = put(outside.path().join("SKILL.md"), "keep target");
        let files = made_up(home.path(), None, &account);
        fs::create_dir_all(account.join("skills")).unwrap();
        fs::create_dir_all(home.path().join(".everyone/skills")).unwrap();
        let link = account.join("RULES.md");
        symlink(&target, &link).unwrap();
        assert!(files.delete(&target).is_err());
        files.delete(&link).unwrap();
        assert!(fs::symlink_metadata(&link).is_err());
        assert!(target.exists());
        for skills in [account.join("skills"), home.path().join(".everyone/skills")] {
            symlink(outside.path(), skills.join("external")).unwrap();
            assert!(files.delete(&skills.join("external/SKILL.md")).is_err(), "{}", skills.display());
        }
        // The user's home folder holds more than the provider's files.
        put(home.path().join("notes/SKILL.md"), "keep");
        symlink(home.path().join("notes"), home.path().join(".everyone/skills/notes")).unwrap();
        assert!(files.delete(&home.path().join(".everyone/skills/notes/SKILL.md")).is_err());
        assert_eq!(fs::read_to_string(target).unwrap(), "keep target");
    }

    #[test]
    fn native_workbench_services_metadata_discovers_and_guards_agent_files() {
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let account = home.path().join("account");
        put(account.join("RULES.md"), "hello");
        put(account.join("commands/old.md"), "old");
        put(home.path().join(".everyone/skills/common/SKILL.md"), "skill");
        put(project.path().join("deep/er/RULES.md"), "deep");
        put(project.path().join("node_modules/x/RULES.md"), "skipped");
        let agent = put(project.path().join(".made-up/agents/reviewer.toml"), "name='review'");
        let other = put(project.path().join("package.json"), "{}");
        let files = made_up(home.path(), Some(project.path()), &account);
        // In the order of the places, each provider's own files first. A skill
        // is one row, named for the skill, and only what every account has is
        // marked as shared.
        assert_eq!(
            files.list().iter().map(|f| (f.scope, f.category, f.name.as_str(), f.legacy, f.shared)).collect::<Vec<_>>(),
            [
                (Scope::Personal, "instructions", "RULES.md", false, false),
                (Scope::Personal, "commands", "old.md", true, false),
                (Scope::Personal, "skills", "common", false, true),
                (Scope::Project, "instructions", "RULES.md", false, false),
                (Scope::Project, "agents", "reviewer.toml", false, false),
            ]
        );
        assert_eq!(files.read(&agent).unwrap(), ("name='review'".into(), false));
        assert!(files.read(&other).is_err());
    }

    #[test]
    fn a_provider_without_accounts_has_no_account_files() {
        let home = tempfile::tempdir().unwrap();
        put(home.path().join(".everyone/skills/common/SKILL.md"), "skill");
        let files = AgentFiles { home: home.path(), project: None, readers: vec![Reader { provider: "made-up", account: None, places: PLACES }] };
        assert_eq!(files.list().iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["common"]);
        assert_eq!(files.creatable(), []);
    }

    #[test]
    fn native_workbench_services_agent_files_lists_a_skill_once_not_every_file_in_it() {
        let home = tempfile::tempdir().unwrap();
        let account = home.path().join("account");
        let root = account.join("skills");
        // A hand-written skill, with the assets a real one carries.
        let skill_file = put(root.join("external-review/SKILL.md"), "review");
        let hidden = [
            put(root.join("external-review/LICENSE.txt"), "mit"),
            put(root.join("external-review/scripts/run.py"), "pass"),
            put(root.join("external-review/references/how.md"), "how"),
            // The marketplace's own copies, which the next sync rewrites.
            put(root.join("synced/1a600a93_b76bb31d/docx/SKILL.md"), "docx"),
            put(root.join("synced/1a600a93_b76bb31d/manifest.json"), "{}"),
            put(root.join("synced/.bucket-1a600a93_b76bb31d"), ""),
        ];
        // A directory that holds no SKILL.md is not a skill.
        fs::create_dir_all(root.join("report")).unwrap();

        let files = made_up(home.path(), None, &account);
        let listed = files.list();
        assert_eq!(listed.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["external-review"]);
        assert_eq!(listed[0].path, skill_file);
        // The row is named and placed by the skill, so the screen shows no
        // second line of path under a title reading `SKILL.md`.
        assert_eq!(listed[0].relative_path, Path::new("external-review"));
        // Nothing inside the marketplace tree is readable through the screen.
        for path in hidden {
            assert!(files.read(&path).is_err(), "{}", path.display());
        }
    }

    #[test]
    fn native_workbench_services_agent_files_write_stays_inside_the_allowlist() {
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let account = home.path().join("account");
        let rules = put(account.join("RULES.md"), "hello");
        put(project.path().join("package.json"), "{}");
        let files = made_up(home.path(), Some(project.path()), &account);
        assert_eq!(files.write(&rules, "hi").unwrap(), 2);
        assert_eq!(fs::read_to_string(&rules).unwrap(), "hi");
        assert_eq!(fs::read_to_string(backup_of(&rules)).unwrap(), "hello");
        // Outside the allowlist: an ordinary project file, and a stranger.
        for path in ["package.json", "notes.md", "../RULES.md"] {
            assert!(files.write(&project.path().join(path), "x").is_err(), "{path}");
        }
        assert!(!project.path().join("notes.md").exists());
        // A file that is not there yet may be made, and then it stops being
        // listed as creatable.
        let local = project.path().join(".made-up/local.json");
        assert_eq!(
            files.creatable().iter().map(|c| (c.scope, c.path.clone())).collect::<Vec<_>>(),
            [(Scope::Project, project.path().join("RULES.md")), (Scope::ProjectLocal, local.clone())]
        );
        files.write(&local, "{}\n").unwrap();
        assert_eq!(fs::read_to_string(&local).unwrap(), "{}\n");
        assert!(!backup_of(&local).exists());
        assert!(!files.creatable().iter().any(|c| c.path == local));
        assert!(files.list().iter().any(|f| f.path == local));
        assert!(files.write(&local, &"x".repeat(MAX_WRITE + 1)).is_err());
    }
}
