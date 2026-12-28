use std::fs;

use super::*;

struct Fixed(Vec<CodeFile>);

impl ProjectCode for Fixed {
    fn in_folder(&self, _: &Path, _: &Path) -> Vec<CodeFile> {
        self.0.clone()
    }

    fn leave_out(&self) -> Support<[&'static str]> {
        Support::No("It has no such option.")
    }
}

fn file(path: &str, commands: &[&str]) -> CodeFile {
    CodeFile { path: path.into(), commands: commands.iter().map(ToString::to_string).collect() }
}

/// An empty folder by its real name.
fn empty() -> (tempfile::TempDir, PathBuf) {
    let kept = tempfile::tempdir().unwrap();
    let folder = kept.path().canonicalize().unwrap();
    (kept, folder)
}

fn git(folder: &Path, args: &[&str]) {
    let alone = ["-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", "-c", "protocol.file.allow=always"];
    let ended = std::process::Command::new("git").args(alone).args(args).current_dir(folder).output().unwrap();
    assert!(ended.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ended.stderr));
}

fn repository(at: &Path) {
    fs::create_dir_all(at.join("deep/inside")).unwrap();
    git(at, &["init", "-q"]);
    git(at, &["commit", "-q", "--allow-empty", "-m", "First"]);
}

fn repository_at(folder: &Path) -> PathBuf {
    repository_of(folder, &checkout_of(folder))
}

#[test]
fn a_subfolder_and_a_worktree_belong_to_their_repository() {
    let (_kept, root) = empty();
    let (project, other) = (root.join("project"), root.join("elsewhere/other"));
    repository(&project);
    git(&project, &["worktree", "add", "-q", other.to_str().unwrap(), "-b", "other"]);
    fs::create_dir_all(other.join("deep")).unwrap();

    assert_eq!(checkout_of(&project.join("deep/inside")), project);
    assert_eq!(checkout_of(&other.join("deep")), other, "the files are read from the worktree itself");
    for folder in [project.join("deep/inside"), other.clone(), other.join("deep")] {
        assert_eq!(repository_at(&folder), project, "{}", folder.display());
    }
    assert_eq!(repository_at(&root), root, "a folder in no repository is its own");
    fs::create_dir(root.join(".git")).unwrap();
    assert_eq!(repository_at(&root.join("elsewhere")), root.join("elsewhere"), "an empty `.git` makes no repository");
}

#[test]
fn a_worktree_of_a_bare_repository_belongs_to_it() {
    let (_kept, root) = empty();
    let (project, bare, other) = (root.join("project"), root.join("project.git"), root.join("other"));
    repository(&project);
    git(&root, &["clone", "-q", "--bare", "project", "project.git"]);
    git(&bare, &["worktree", "add", "-q", other.to_str().unwrap(), "-b", "other"]);
    assert_eq!(repository_at(&other), bare);
}

/// Its code is someone else's, and changes without the repository around it.
#[test]
fn a_submodule_is_a_repository_of_its_own() {
    let (_kept, root) = empty();
    let (library, project) = (root.join("library"), root.join("project"));
    repository(&library);
    repository(&project);
    git(&project, &["submodule", "add", "-q", library.to_str().unwrap(), "library"]);
    assert_eq!(repository_at(&project.join("library")), project.join("library"));
}

#[test]
fn a_folder_that_names_another_repository_does_not_inherit_its_trust() {
    let (_kept, root) = empty();
    let (project, worktree, copied) = (root.join("project"), root.join("worktree"), root.join("copied"));
    repository(&project);
    git(&project, &["worktree", "add", "-q", worktree.to_str().unwrap(), "-b", "other"]);
    fs::create_dir(&copied).unwrap();

    for named in [project.join(".git"), project.join(".git/worktrees/worktree")] {
        fs::write(copied.join(".git"), format!("gitdir: {}\n", named.display())).unwrap();
        assert_eq!(repository_at(&copied), copied, "it names {}", named.display());
    }
}

#[test]
fn a_folder_that_a_repository_carries_does_not_end_the_search_for_its_root() {
    let (_kept, project) = empty();
    repository(&project);
    fs::create_dir(project.join("deep/.jj")).unwrap();
    assert_eq!(checkout_of(&project.join("deep/inside")), project);

    let (_kept, alone) = empty();
    fs::create_dir_all(alone.join(".jj")).unwrap();
    fs::create_dir_all(alone.join("deep")).unwrap();
    assert_eq!(checkout_of(&alone.join("deep")), alone, "a repository without git has a root too");
}

#[test]
fn ateliers_own_hook_and_a_file_with_no_command_ask_nothing() {
    let code = Fixed(vec![
        file("own", &OWN_HOOK),
        file("empty", &[]),
        file("mixed", &["atelier hook doing || true", "atelier hook doing; rm notes", "make"]),
    ]);
    let left = files_in(&code, Path::new("/"), Path::new("/"));
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].path.to_str().unwrap(), &left[0].commands[..]), ("mixed", &["atelier hook doing; rm notes".to_string(), "make".to_string()][..]));
}

fn question(files: Vec<CodeFile>) -> Question {
    Question {
        cli: provider_with_project_code(),
        folder: "/work/project/deep".into(),
        checkout: "/work/project".into(),
        repository: "/work/project".into(),
        files,
        trusted_before: false,
        trusted: TRUSTED.subscribe(),
    }
}

fn provider_with_project_code() -> &'static dyn CliAdapter {
    *crate::provider_cli::all().iter().find(|cli| cli.project_code().yes().is_some()).unwrap()
}

#[test]
fn the_question_names_each_file_and_its_commands() {
    let event = question(vec![file("/work/project/.hooks", &["make", "make check"]), file("/home/.hooks", &["lint"])]).event("chat", "ask");
    let title = event["title"].as_str().unwrap();
    assert!(title.contains("\n.hooks\n- make\n- make check\n/home/.hooks\n- lint"), "{title}");
    assert_eq!(event["input"]["files"][0], json!({"path": ".hooks", "commands": ["make", "make check"]}));
    let options = event["options"].as_array().unwrap();
    assert_eq!(options.first().unwrap()["label"], "Trust and start");
    assert_eq!(options.last().unwrap()["label"], "Don't start");
}

#[test]
fn a_command_cannot_hide_a_part_of_itself() {
    assert_eq!(shown("make\u{202e}\u{1b}[8m\nrm notes"), "make\\u{202e}\\u{1b}[8m\\nrm notes");
    assert_eq!(shown("größe 測試"), "größe 測試");
    let long = shown(&"x".repeat(SHOWN_CHARACTERS + 5));
    assert!(long.ends_with("… (1005 characters)"), "{long}");

    let many: Vec<String> = (0..SHOWN_COMMANDS + 3).map(|at| format!("make {at}")).collect();
    let text = question(vec![CodeFile { path: "/work/project/.hooks".into(), commands: many }]).text();
    assert!(text.contains("- make 49") && !text.contains("- make 50") && text.contains("And 3 more."), "{text}");
}

#[test]
fn an_agent_that_needs_no_repository_starts_in_an_empty_folder() {
    let cleared = outside_a_project(provider_with_project_code()).unwrap();
    let folder = cleared.folder().unwrap().to_path_buf();
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    drop(cleared);
    assert!(!folder.exists());

    let without = crate::provider_cli::all().iter().find(|cli| cli.project_code().yes().is_none()).unwrap();
    assert!(outside_a_project(*without).unwrap().folder().is_none(), "another provider starts as it did");
}
