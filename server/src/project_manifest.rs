//! One authoritative, versioned description of a project.
//!
//! The file is deliberately usable without the Atelier service: command-line
//! setup, provider session policy and repository hooks all need the same answer.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const SCHEMA_VERSION: u32 = 1;
pub const REPOSITORY_MANIFEST: &str = ".atelier/project.toml";
/// The project's own instructions, kept beside its manifest so that one choice
/// of home — the repository or this computer — governs both.
pub const INSTRUCTIONS_FILE: &str = "instructions.md";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProjectManifest {
    pub schema_version: u32,
    pub project: ProjectSettings,
    /// What this project's chats are called (workbench::chat_name). Empty
    /// means the app's own rule.
    #[serde(default, skip_serializing_if = "ChatNameSettings::is_empty")]
    pub chat_name: ChatNameSettings,
    /// What tasks need to know about the project (docs/tasks.md, "Visual
    /// files"). Empty means the app's own defaults.
    #[serde(default, skip_serializing_if = "TaskSettings::is_empty")]
    pub tasks: TaskSettings,
}

/// Older manifests also carry `use_beads`, `[git]`, `[beads]`,
/// `[verification]`, `[review]` and `[cross_project]` — the board, landing,
/// checks and external review settings. Those have been removed; serde ignores the keys,
/// so such a manifest still reads, and the next save leaves them out.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProjectSettings {
    pub display_name: String,
    #[serde(default)]
    pub summary: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct TaskSettings {
    /// The files whose change shows on screen: extensions (`.tsx`) or globs
    /// (`assets/**/*.svg`). A `feature` or `bug` whose commits change one
    /// needs screenshots. Empty means the app's own list
    /// (`workbench::tasks::visual::DEFAULT_VISUAL_FILES`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub visual_files: Vec<String>,
    /// The test harness's config files (`vitest.config.ts`, `Cargo.toml`, …):
    /// hashed when a checked task is approved, like each check's own files,
    /// so loosening the harness shows (docs/tasks.md, "Checks").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub harness: Vec<String>,
    /// The project's whole test command, run with every check at `done`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_command: Option<String>,
}

impl TaskSettings {
    pub fn is_empty(&self) -> bool { self.visual_files.is_empty() && self.harness.is_empty() && self.test_command.is_none() }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct ChatNameSettings {
    #[serde(default)]
    pub parts: Vec<ChatNamePart>,
}

impl ChatNameSettings {
    pub fn is_empty(&self) -> bool { self.parts.is_empty() }
}

/// One piece of a chat's name, in the order the manager arranged them.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatNamePart {
    /// The chat's own title, from its agent.
    Title,
    /// Words put in as they are, usually a separator.
    Text { text: String },
    /// What a pattern finds in something the chat knows about itself.
    Extract { source: ChatNameSource, pattern: String },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChatNameSource { Worktree, Branch, Path }

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ManifestStorage { Personal, Repository }

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct LocatedManifest {
    pub manifest: ProjectManifest,
    pub path: PathBuf,
    pub storage: ManifestStorage,
    /// What the project tells its agents, in its own words. Empty when the
    /// project has not written any.
    #[serde(default)]
    pub instructions: String,
}

#[derive(Debug, Default, Deserialize)]
struct LegacyManifest {
    name: Option<String>,
    review: Option<LegacyReview>,
}

#[derive(Debug, Default, Deserialize)]
struct LegacyReview { persona: Option<String>, proves: Option<String> }

fn git(root: &Path, args: &[&str]) -> String {
    crate::routes::git_command_blocking(root).and_then(|mut git| git.args(args).output()).ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_default()
}

/// The repository a folder belongs to: git's common directory, the same for
/// every worktree of it, or the folder itself outside a repository.
///
/// Every reading of a project's manifest asks this, and the open window asks
/// for manifests all the time, so asking git each time started a process
/// every second or two for as long as a window was open. The answer is kept
/// for as long as the folder's own `.git` entry stays what it was.
pub fn git_identity(root: &Path) -> PathBuf {
    static KEPT: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, (GitEntry, PathBuf)>>> =
        std::sync::LazyLock::new(Default::default);
    let entry = GitEntry::of(root);
    if let Some((kept, identity)) = KEPT.lock().unwrap().get(root) {
        if kept.still(&entry) {
            return identity.clone();
        }
    }
    let common = git(root, &["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    let identity = if common.is_empty() { root.to_path_buf() } else { PathBuf::from(common) };
    KEPT.lock().unwrap().insert(root.to_path_buf(), (entry, identity.clone()));
    identity
}

/// What a folder's `.git` entry is, as far as it decides which repository the
/// folder belongs to.
#[derive(Clone, PartialEq)]
enum GitEntry {
    /// The repository's own directory.
    Directory,
    /// A worktree's pointer file, by size and time written.
    Pointer(u64, Option<std::time::SystemTime>),
    /// None: the folder is inside a repository further up or in none, which
    /// nothing in the folder itself says, so the answer is asked again after
    /// a while.
    Absent(std::time::Instant),
}

/// How long the answer stands for a folder with no `.git` entry of its own.
const ABSENT_STANDS: std::time::Duration = std::time::Duration::from_secs(60);

impl GitEntry {
    fn of(root: &Path) -> Self {
        match fs::symlink_metadata(root.join(".git")) {
            Ok(meta) if meta.is_dir() => Self::Directory,
            Ok(meta) => Self::Pointer(meta.len(), meta.modified().ok()),
            Err(_) => Self::Absent(std::time::Instant::now()),
        }
    }

    /// Whether an answer made when the entry was `self` still holds now that
    /// it is `now`.
    fn still(&self, now: &Self) -> bool {
        match (self, now) {
            (Self::Absent(then), Self::Absent(at)) => at.duration_since(*then) < ABSENT_STANDS,
            (kept, now) => kept == now,
        }
    }
}

pub fn project_id(root: &Path) -> String {
    let identity = fs::canonicalize(git_identity(root)).unwrap_or_else(|_| git_identity(root));
    let digest = Sha256::digest(identity.to_string_lossy().as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn personal_path(root: &Path, data_dir: &Path) -> PathBuf {
    personal_folder(root, data_dir).join("project.toml")
}

/// The project's own folder in the data folder, the same for every worktree.
/// What belongs to the user rather than to the project stays here whatever
/// its Settings location is: its memory and its choices for tasks.
pub fn personal_folder(root: &Path, data_dir: &Path) -> PathBuf {
    data_dir.join("projects").join(project_id(root))
}

/// The main folder of the repository `root` belongs to, or `root` itself.
pub fn main_folder(root: &Path) -> PathBuf {
    let identity = git_identity(root);
    match identity.parent() {
        Some(main) if identity.file_name().is_some_and(|name| name == ".git") => main.to_path_buf(),
        _ => root.to_path_buf(),
    }
}

/// Whether git tracks `file`, a path from `root`.
pub fn is_tracked(root: &Path, file: &str) -> bool {
    !git(root, &["ls-files", "--", file]).is_empty()
}

pub fn repository_path(root: &Path) -> PathBuf { root.join(REPOSITORY_MANIFEST) }

pub fn locate(root: &Path, data_dir: &Path) -> Option<LocatedManifest> {
    let repository = repository_path(root);
    let (path, storage) = if repository.is_file() {
        (repository, ManifestStorage::Repository)
    } else {
        let personal = personal_path(root, data_dir);
        if !personal.is_file() && migrate_legacy(root, data_dir).is_err() {
            return None;
        }
        (personal, ManifestStorage::Personal)
    };
    let _ = carry_retired_fields_forward(&path);
    read(&path).ok().map(|manifest| LocatedManifest {
        instructions: read_instructions(&path), manifest, path, storage,
    })
}

fn old_personal_path(root: &Path, data_dir: &Path) -> PathBuf {
    data_dir.join("projects").join(format!("{}.toml", project_id(root)))
}

/// Convert the previous declaration exactly once. No runtime reader consumes
/// it after this function returns: a successful conversion deletes the source.
pub fn migrate_legacy(root: &Path, data_dir: &Path) -> Result<Option<PathBuf>, String> {
    let external = old_personal_path(root, data_dir);
    let in_repo = root.join("machinery.toml");
    let source = if external.is_file() { external } else if in_repo.is_file() { in_repo } else { return Ok(None) };
    let text = fs::read_to_string(&source).map_err(|error| error.to_string())?;
    let legacy: LegacyManifest = toml::from_str(&text).map_err(|error| format!("{} could not be migrated: {error}", source.display()))?;
    let fallback = infer(root);
    let review = legacy.review.unwrap_or_default();
    let manifest = ProjectManifest {
        schema_version: SCHEMA_VERSION,
        project: ProjectSettings {
            display_name: legacy.name.unwrap_or(fallback.project.display_name),
            summary: review.persona.unwrap_or_default(),
        },
        chat_name: ChatNameSettings::default(),
        tasks: TaskSettings::default(),
    };
    let destination = personal_path(root, data_dir);
    write_atomic(&destination, &manifest)?;
    let mut carried: Vec<String> = infer_instructions(root).lines().map(str::to_string).collect();
    if let Some(proves) = review.proves.filter(|text| !text.trim().is_empty()) {
        carried.push(format!("Required evidence: {proves}"));
    }
    if !carried.is_empty() { write_instructions(&destination, &carried.join("\n"))?; }
    fs::remove_file(&source).map_err(|error| format!("{} was migrated but could not be removed: {error}", source.display()))?;
    Ok(Some(destination))
}

pub fn read(path: &Path) -> Result<ProjectManifest, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("{} could not be loaded: {error}", path.display()))?;
    let manifest: ProjectManifest = toml::from_str(&text)
        .map_err(|error| format!("{} is not a valid project manifest: {error}", path.display()))?;
    validate(&manifest)?;
    Ok(manifest)
}

pub fn validate(manifest: &ProjectManifest) -> Result<(), String> {
    if manifest.schema_version != SCHEMA_VERSION {
        return Err(format!("project manifest schema {} is not supported", manifest.schema_version));
    }
    if manifest.project.display_name.trim().is_empty() { return Err("display_name cannot be empty".into()); }
    Ok(())
}

pub fn write_atomic(path: &Path, manifest: &ProjectManifest) -> Result<(), String> {
    validate(manifest)?;
    let parent = path.parent().ok_or_else(|| "manifest has no parent directory".to_string())?;
    fs::create_dir_all(parent).map_err(|error| format!("{} could not be created: {error}", parent.display()))?;
    let text = toml::to_string_pretty(manifest).map_err(|error| error.to_string())?;
    write_text_atomic(path, &text)
}

fn write_text_atomic(path: &Path, text: &str) -> Result<(), String> {
    let parent = path.parent().ok_or_else(|| "file has no parent directory".to_string())?;
    fs::create_dir_all(parent).map_err(|error| format!("{} could not be created: {error}", parent.display()))?;
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("settings");
    let temporary = parent.join(format!(".{name}.{}.tmp", std::process::id()));
    let mut file = fs::File::create(&temporary).map_err(|error| error.to_string())?;
    file.write_all(text.as_bytes()).and_then(|_| file.sync_all()).map_err(|error| error.to_string())?;
    fs::rename(&temporary, path).map_err(|error| error.to_string())
}

pub fn infer(root: &Path) -> ProjectManifest {
    let name = root.file_name().and_then(|name| name.to_str()).unwrap_or("Project").to_string();
    ProjectManifest {
        schema_version: SCHEMA_VERSION,
        project: ProjectSettings { display_name: name, summary: String::new() },
        chat_name: ChatNameSettings::default(),
        tasks: TaskSettings::default(),
    }
}

/// What a freshly inferred project would have said about itself, for the
/// instructions file the Add Project dialog offers to start from.
pub fn infer_instructions(root: &Path) -> String {
    let mut lines = Vec::new();
    if root.join("package.json").is_file() {
        lines.push("Setup command: npm install".to_string());
        lines.push("Start command: npm run dev".to_string());
        lines.push("Build command: npm run build".to_string());
        lines.push("This project requires visual proof for interface changes.".to_string());
    }
    lines.join("\n")
}

/// A manifest that says only a name.
pub fn named(name: &str) -> ProjectManifest {
    let name = if name.trim().is_empty() { "Project" } else { name.trim() };
    ProjectManifest {
        schema_version: SCHEMA_VERSION,
        project: ProjectSettings { display_name: name.into(), summary: String::new() },
        chat_name: ChatNameSettings::default(),
        tasks: TaskSettings::default(),
    }
}

pub fn create(root: &Path, data_dir: &Path, storage: ManifestStorage, manifest: &ProjectManifest) -> Result<PathBuf, String> {
    let path = match storage { ManifestStorage::Personal => personal_path(root, data_dir), ManifestStorage::Repository => repository_path(root) };
    if path.exists() { return Err(format!("{} already exists", path.display())); }
    write_atomic(&path, manifest)?;
    Ok(path)
}

/// The instructions file that belongs to the manifest at `manifest_path`.
pub fn instructions_path(manifest_path: &Path) -> PathBuf {
    manifest_path.with_file_name(INSTRUCTIONS_FILE)
}

/// A project with nothing to say reads the same as a project that has not been
/// asked yet, so a missing file is empty text rather than an error.
pub fn read_instructions(manifest_path: &Path) -> String {
    fs::read_to_string(instructions_path(manifest_path))
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

/// Blank instructions leave no file behind: an empty file and no file would
/// otherwise be two spellings of the same thing.
pub fn write_instructions(manifest_path: &Path, text: &str) -> Result<(), String> {
    let path = instructions_path(manifest_path);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("{} could not be removed: {error}", path.display())),
        };
    }
    write_text_atomic(&path, &format!("{trimmed}\n"))
}

/// The settings that existed only to become prompt text, as they were written
/// before a project could say these things in its own words.
#[derive(Debug, Default, Deserialize)]
struct RetiredPromptFields {
    #[serde(default)] development: DevelopmentSettings,
    #[serde(default)] deployment: DeploymentSettings,
    #[serde(default)] review: RetiredReviewFields,
    #[serde(default)] verification: RetiredVerificationFields,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct DevelopmentSettings {
    #[serde(default)] setup_command: String,
    #[serde(default)] start_command: String,
    #[serde(default)] build_command: String,
}

#[derive(Debug, Default, Deserialize)]
struct DeploymentSettings {
    #[serde(default)] command: String,
    #[serde(default)] requires_confirmation: bool,
}

#[derive(Debug, Default, Deserialize)]
struct RetiredReviewFields {
    #[serde(default)] evidence_requirements: String,
}

#[derive(Debug, Default, Deserialize)]
struct RetiredVerificationFields {
    #[serde(default)] visual_proof_for_ui_changes: bool,
}

fn development_lines(development: &DevelopmentSettings) -> Vec<String> {
    [
        ("Setup", &development.setup_command),
        ("Start", &development.start_command),
        ("Build", &development.build_command),
    ]
    .into_iter()
    .filter(|(_, command)| !command.trim().is_empty())
    .map(|(label, command)| format!("{label} command: {command}"))
    .collect()
}

/// What the retired fields used to make the session say, word for word, so a
/// project that is carried forward keeps telling its agents the same thing.
fn retired_lines(retired: &RetiredPromptFields) -> Vec<String> {
    let mut lines = development_lines(&retired.development);
    if !retired.review.evidence_requirements.trim().is_empty() {
        lines.push(format!("Required evidence: {}", retired.review.evidence_requirements));
    }
    // Only the requirement is carried. "Does not require visual proof" was a
    // sentence the settings screen produced whether or not anyone meant it,
    // and an instructions file is written by someone who meant it.
    if retired.verification.visual_proof_for_ui_changes {
        lines.push("This project requires visual proof for interface changes.".into());
    }
    if !retired.deployment.command.trim().is_empty() {
        lines.push(format!("Deployment command: {}", retired.deployment.command));
        if retired.deployment.requires_confirmation {
            lines.push("Ask for explicit permission immediately before running the deployment command.".into());
        }
    }
    lines
}

/// Move a manifest's retired prompt settings into its instructions file.
///
/// Serde drops unknown keys in silence, so without this a project that had
/// written setup commands and evidence requirements would simply stop saying
/// them, with nothing on screen to show what was lost. The keys are removed
/// from the manifest as the text is written, which is what makes this run at
/// most once per project.
pub fn carry_retired_fields_forward(path: &Path) -> Result<bool, String> {
    let Ok(text) = fs::read_to_string(path) else { return Ok(false) };
    let Ok(retired) = toml::from_str::<RetiredPromptFields>(&text) else { return Ok(false) };
    // Edited rather than re-serialised: a repository manifest is a tracked
    // file, and a migration that reordered every section would bury the one
    // change it made in a diff of the whole file.
    let Ok(mut document) = text.parse::<toml_edit::DocumentMut>() else { return Ok(false) };
    let mut stripped = document.remove("development").is_some() | document.remove("deployment").is_some();
    for (section, key) in [("review", "evidence_requirements"), ("verification", "visual_proof_for_ui_changes")] {
        if let Some(inner) = document.get_mut(section).and_then(|item| item.as_table_mut()) {
            stripped |= inner.remove(key).is_some();
        }
    }
    if !stripped { return Ok(false) }
    let carried = retired_lines(&retired);
    if !carried.is_empty() {
        let existing = read_instructions(path);
        let joined = if existing.is_empty() { carried.join("\n") } else { format!("{existing}\n\n{}", carried.join("\n")) };
        write_instructions(path, &joined)?;
    }
    write_text_atomic(path, &document.to_string())
        .map(|()| true)
        .map_err(|error| format!("{} kept its retired settings: {error}", path.display()))
}

/// What a project shares: everything that follows its Settings location.
/// `project.toml` is last, because its place decides where the rest is read.
const SHARED: [&str; 6] = [INSTRUCTIONS_FILE, "library.json", "skills", "task-types.json", "workflows.json", "project.toml"];

/// Moves everything a project shares to `storage`.
///
/// An old copy at the destination is one that nothing reads. It is set aside
/// in the project's folder in the data folder, never deleted and never mixed
/// with the current settings. A failure puts every file back.
pub fn move_to(root: &Path, data_dir: &Path, storage: ManifestStorage) -> Result<PathBuf, String> {
    let located = locate(root, data_dir).ok_or_else(|| "project has no manifest".to_string())?;
    if located.storage == storage { return Ok(located.path); }
    let destination = match storage { ManifestStorage::Personal => personal_path(root, data_dir), ManifestStorage::Repository => repository_path(root) };
    let old = unused_folder(&personal_folder(root, data_dir).join("replaced-settings"));
    let steps = SHARED.iter().map(|name| (destination.with_file_name(name), old.join(name)))
        .chain(SHARED.iter().map(|name| (located.path.with_file_name(name), destination.with_file_name(name))));
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (from, to) in steps {
        if fs::symlink_metadata(&from).is_err() { continue; }
        if let Err(error) = relocate(&from, &to) {
            let mut said = format!("Could not move {}: {error}", from.display());
            for (from, to) in moved.iter().rev() {
                if let Err(error) = relocate(to, from) {
                    said.push_str(&format!("; {} remains at {}: {error}", from.display(), to.display()));
                }
            }
            return Err(said);
        }
        moved.push((from, to));
    }
    Ok(destination)
}

/// A folder in `parent` named for the current time that does not exist yet.
fn unused_folder(parent: &Path) -> PathBuf {
    let name = chrono::Local::now().format("%Y-%m-%d-%H%M%S").to_string();
    std::iter::once(name.clone()).chain((2..).map(|n| format!("{name}-{n}")))
        .map(|name| parent.join(name)).find(|folder| !folder.exists()).unwrap()
}

/// Moves a file or a folder, also to another file system.
fn relocate(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(parent) = to.parent() { fs::create_dir_all(parent)?; }
    match fs::rename(from, to) {
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {}
        done => return done,
    }
    let folder = fs::symlink_metadata(from)?.is_dir();
    let copied = if folder { crate::identity::copy_tree(from, to) } else { fs::copy(from, to).map(drop) };
    if let Err(error) = copied {
        let _ = if folder { fs::remove_dir_all(to) } else { fs::remove_file(to) };
        return Err(error);
    }
    if folder { fs::remove_dir_all(from) } else { fs::remove_file(from) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    /// The repository a folder belongs to is kept while the folder's `.git`
    /// entry is what it was, and asked again as soon as it is not.
    #[test]
    fn a_folders_repository_is_kept_until_its_git_entry_changes() {
        let tmp = tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap().join("example");
        fs::create_dir_all(&root).unwrap();
        assert_eq!(git_identity(&root), root, "a folder in no repository is its own");
        let made = crate::routes::git_command_blocking(&root).unwrap().args(["init", "--quiet"]).status().unwrap();
        assert!(made.success());
        assert_eq!(git_identity(&root), root.join(".git"), "the folder became a repository");

        let directory = GitEntry::Directory;
        assert!(directory.still(&GitEntry::Directory));
        let written = std::time::SystemTime::now();
        assert!(!directory.still(&GitEntry::Pointer(40, Some(written))));
        assert!(!GitEntry::Pointer(40, Some(written)).still(&GitEntry::Pointer(41, Some(written))));
        let then = std::time::Instant::now();
        assert!(GitEntry::Absent(then).still(&GitEntry::Absent(then + std::time::Duration::from_secs(5))));
        assert!(!GitEntry::Absent(then).still(&GitEntry::Absent(then + ABSENT_STANDS)));
    }

    #[test]
    fn project_manifest_round_trips_and_moves_without_two_truths() {
        let tmp = tempdir().unwrap();
        let repo = tmp.path().join("example");
        let data = tmp.path().join("data");
        fs::create_dir_all(&repo).unwrap();
        let mut manifest = infer(&repo);
        manifest.project.summary = "ours".into();
        create(&repo, &data, ManifestStorage::Personal, &manifest).unwrap();
        let found = locate(&repo, &data).unwrap();
        assert_eq!(found.manifest, manifest);
        assert_eq!(found.storage, ManifestStorage::Personal);
        move_to(&repo, &data, ManifestStorage::Repository).unwrap();
        assert!(!personal_path(&repo, &data).exists());
        assert_eq!(locate(&repo, &data).unwrap().storage, ManifestStorage::Repository);
    }

    /// The data folder and the repository may be on different file systems,
    /// where a rename fails and the files are copied.
    #[cfg(target_os = "linux")]
    #[test]
    fn settings_move_between_file_systems() {
        use std::os::unix::fs::MetadataExt;
        let disk = tempdir().unwrap();
        let Ok(memory) = tempfile::tempdir_in("/dev/shm") else { return };
        if fs::metadata(disk.path()).unwrap().dev() == fs::metadata(memory.path()).unwrap().dev() { return; }
        let (repo, data) = (disk.path().join("example"), memory.path().join("data"));
        fs::create_dir_all(&repo).unwrap();
        let path = create(&repo, &data, ManifestStorage::Personal, &infer(&repo)).unwrap();
        write_instructions(&path, "Never touch port 3008.").unwrap();
        let skill = "skills/review/scripts/check.sh";
        fs::create_dir_all(path.with_file_name(skill).parent().unwrap()).unwrap();
        fs::write(path.with_file_name(skill), "exit 0").unwrap();

        let moved = move_to(&repo, &data, ManifestStorage::Repository).unwrap();
        assert_eq!(read_instructions(&moved), "Never touch port 3008.");
        assert_eq!(fs::read_to_string(moved.with_file_name(skill)).unwrap(), "exit 0");
        assert!(!path.exists() && !path.with_file_name("skills").exists());
    }

    /// A move that fails partway leaves the settings as they were.
    #[test]
    fn a_failed_move_puts_every_file_back() {
        let tmp = tempdir().unwrap();
        let repo = tmp.path().join("example");
        let data = tmp.path().join("data");
        fs::create_dir_all(repo.join(".atelier")).unwrap();
        let path = create(&repo, &data, ManifestStorage::Personal, &infer(&repo)).unwrap();
        write_instructions(&path, "Never touch port 3008.").unwrap();
        fs::write(repo.join(".atelier/instructions.md"), "old").unwrap();
        fs::write(repo.join(".atelier/library.json"), "{}").unwrap();
        // The old copy cannot be set aside: a file is in the way.
        fs::write(personal_folder(&repo, &data).join("replaced-settings"), "").unwrap();
        assert!(move_to(&repo, &data, ManifestStorage::Repository).is_err());
        assert_eq!(locate(&repo, &data).unwrap().storage, ManifestStorage::Personal);
        assert_eq!(locate(&repo, &data).unwrap().instructions, "Never touch port 3008.");
        assert_eq!(fs::read_to_string(repo.join(".atelier/instructions.md")).unwrap(), "old");
        assert_eq!(fs::read_to_string(repo.join(".atelier/library.json")).unwrap(), "{}");
    }

    /// A chat name template is written as a list of tables the manager could
    /// read and edit manually, and reads back as it was arranged (bw-mv45).
    /// A manifest without one writes no `[chat_name]` at all.
    #[test]
    fn a_chat_name_template_round_trips_through_the_file() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("project.toml");
        let mut manifest = named("Example");
        write_atomic(&path, &manifest).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("chat_name"));

        manifest.chat_name.parts = vec![
            ChatNamePart::Extract { source: ChatNameSource::Worktree, pattern: "bw-[a-z0-9]+".into() },
            ChatNamePart::Text { text: ": ".into() },
            ChatNamePart::Title,
        ];
        write_atomic(&path, &manifest).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("[[chat_name.parts]]"), "{text}");
        assert!(text.contains(r#"kind = "extract""#), "{text}");
        assert_eq!(read(&path).unwrap(), manifest);
    }

    /// A project's own visual files are a short list under `[tasks]`; a
    /// manifest without one writes no `[tasks]` and gets the defaults.
    #[test]
    fn visual_files_round_trip_under_tasks() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("project.toml");
        let mut manifest = named("Example");
        write_atomic(&path, &manifest).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("[tasks]"));
        manifest.tasks.visual_files = vec![".rs".into(), "assets/**/*.svg".into()];
        write_atomic(&path, &manifest).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("[tasks]") && text.contains("visual_files"), "{text}");
        assert_eq!(read(&path).unwrap(), manifest);
    }

    /// A move changes where the settings live, not what they say. The
    /// instructions are settings, so they travel with the manifest rather
    /// than staying behind in the home the project just left (bw-a9ln.4).
    #[test]
    fn instructions_move_with_the_manifest_and_leave_nothing_behind() {
        let tmp = tempdir().unwrap();
        let repo = tmp.path().join("example");
        let data = tmp.path().join("data");
        fs::create_dir_all(&repo).unwrap();
        let manifest = infer(&repo);
        let path = create(&repo, &data, ManifestStorage::Personal, &manifest).unwrap();
        write_instructions(&path, "Never touch port 3008.").unwrap();

        let moved = move_to(&repo, &data, ManifestStorage::Repository).unwrap();
        assert_eq!(read_instructions(&moved), "Never touch port 3008.");
        assert!(!instructions_path(&path).exists());
        assert_eq!(locate(&repo, &data).unwrap().instructions, "Never touch port 3008.");
    }

    /// Blank instructions and no instructions are one state, not two, so a
    /// reader who clears the editor does not leave an empty file that the
    /// next move would carry around (bw-a9ln.4).
    #[test]
    fn clearing_the_instructions_removes_the_file() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("project.toml");
        write_instructions(&path, "Something").unwrap();
        assert!(instructions_path(&path).exists());
        write_instructions(&path, "   \n ").unwrap();
        assert!(!instructions_path(&path).exists());
        assert_eq!(read_instructions(&path), "");
    }

    /// Serde drops keys it does not know without a word, so a project written
    /// before the instructions file would have gone quiet: its setup commands
    /// and evidence requirement would stop reaching any session, with nothing
    /// on screen to show what was lost (bw-a9ln.3).
    #[test]
    fn a_manifest_written_before_instructions_keeps_saying_what_it_said() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("project.toml");
        fs::write(&path, concat!(
            "schema_version = 1\n",
            "[project]\ndisplay_name = \"Keystone\"\nuse_beads = false\n",
            "[verification]\nvisual_proof_for_ui_changes = true\n",
            "[review]\nexternal_review = \"always\"\nevidence_requirements = \"Show the screen\"\n",
            "[development]\nsetup_command = \"npm install\"\nstart_command = \"npm run dev\"\nbuild_command = \"\"\n",
            "[deployment]\ncommand = \"deploy it\"\nrequires_confirmation = true\n",
        )).unwrap();

        assert!(carry_retired_fields_forward(&path).unwrap());
        let carried = read_instructions(&path);
        assert_eq!(carried, concat!(
            "Setup command: npm install\n",
            "Start command: npm run dev\n",
            "Required evidence: Show the screen\n",
            "This project requires visual proof for interface changes.\n",
            "Deployment command: deploy it\n",
            "Ask for explicit permission immediately before running the deployment command.",
        ));
        assert_eq!(read(&path).unwrap().project.display_name, "Keystone");
        // And the file is edited, not rewritten: what stayed, stayed as it was.
        let after = fs::read_to_string(&path).unwrap();
        assert!(after.starts_with("schema_version = 1\n[project]\ndisplay_name = \"Keystone\""), "{after}");
        assert!(!after.contains("development"), "{after}");

        // Running again finds nothing to carry, so the text is not doubled.
        assert!(!carry_retired_fields_forward(&path).unwrap());
        assert_eq!(read_instructions(&path), carried);
    }

    /// A project that never had the retired settings must not be rewritten,
    /// or every read would dirty a repository's tracked manifest (bw-a9ln.3).
    #[test]
    fn a_manifest_without_retired_settings_is_left_alone() {
        let tmp = tempdir().unwrap();
        let repo = tmp.path().join("example");
        let data = tmp.path().join("data");
        fs::create_dir_all(&repo).unwrap();
        let path = create(&repo, &data, ManifestStorage::Personal, &infer(&repo)).unwrap();
        let before = fs::read_to_string(&path).unwrap();
        assert!(!carry_retired_fields_forward(&path).unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn a_manifest_with_the_retired_board_settings_still_reads() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("project.toml");
        fs::write(&path, r#"schema_version = 1

[project]
display_name = "Old"
use_beads = true

[git]
completed_work_branch = "main"
agents_may_merge_completed_work = true
protected_branches = ["main"]

[beads]
issue_id_prefix = "old"
work_areas = ["server"]

[verification]
commands = [{ name = "Rust tests", command = "cargo test" }]

[review]
external_review = "always"

[cross_project]
delivery_projects = []
"#).unwrap();
        let manifest = read(&path).unwrap();
        assert_eq!(manifest.project.display_name, "Old");
        write_atomic(&path, &manifest).unwrap();
        let written = fs::read_to_string(&path).unwrap();
        assert!(!written.contains("beads"), "{written}");
        assert!(!written.contains("external_review"), "{written}");
    }

    #[test]
    fn project_manifest_migrates_once_and_removes_the_old_declaration() {
        let tmp = tempdir().unwrap();
        let repo = tmp.path().join("example");
        let data = tmp.path().join("data");
        fs::create_dir_all(&repo).unwrap();
        let old = old_personal_path(&repo, &data);
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        fs::write(&old, "name = \"Example\"\nprefix = \"ex\"\nlands_on = \"ship\"\nagent_merges = true\nchecks = \"make test\"\n").unwrap();
        let found = locate(&repo, &data).unwrap();
        assert_eq!(found.manifest.project.display_name, "Example");
        assert!(!old.exists());
    }
}
