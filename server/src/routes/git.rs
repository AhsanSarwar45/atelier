//! Git route handlers for reading and changing a project's repository.
//!
//! Every route is handed an absolute working directory, runs it through
//! [`validate_path_security`], and then shells out to the real `git` binary.

use axum::{
    extract::rejection::{JsonRejection, QueryRejection},
    extract::{FromRequest, FromRequestParts, Query, Request},
    http::{request::Parts, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::Mutex as AsyncMutex;

use super::validate_path_security;

/// Query parameters for the branch status endpoint.
#[derive(Deserialize)]
pub struct GitStatusParams {
    /// Path to the git repository.
    pub path: String,
    /// Branch name to check status for.
    pub branch: String,
}

/// Response body for the branch status endpoint.
#[derive(Serialize)]
pub struct BranchStatusResponse {
    /// Whether the branch exists.
    pub exists: bool,
    /// Number of commits ahead of main.
    pub ahead: i32,
    /// Number of commits behind main.
    pub behind: i32,
    /// Whether there are uncommitted changes.
    pub dirty: bool,
}

/// Get the status of a git branch relative to main.
///
/// # Endpoint
///
/// `GET /api/git/branch-status?path=...&branch=...`
///
/// # Response
///
/// Returns branch existence, ahead/behind counts, and dirty status.
///
/// Older than the panel's ten routes below, and its answer keeps its own
/// older shape — but it is turned away the way they are, through [`GitQuery`]
/// and [`checked_repo`], rather than through a second hand-built `{ error }`
/// beside a rejection the framework answered in plain text (bw-8dp8.11).
pub async fn branch_status(GitQuery(params): GitQuery<GitStatusParams>) -> Answer {
    let repo = checked_repo(&params.path)?;

    // Check if branch exists
    if !check_branch_exists(&repo, &params.branch).await {
        return Ok(Json(BranchStatusResponse {
            exists: false,
            ahead: 0,
            behind: 0,
            dirty: false,
        })
        .into_response());
    }

    // Get ahead/behind counts relative to main
    let (ahead, behind) = get_ahead_behind(&repo, &params.branch).await;

    // Check for uncommitted changes
    let dirty = check_dirty(&repo).await;

    Ok(Json(BranchStatusResponse {
        exists: true,
        ahead,
        behind,
        dirty,
    })
    .into_response())
}

/// Check if a branch exists in the repository.
async fn check_branch_exists(repo: &Path, branch: &str) -> bool {
    let output = super::git_output(
        repo,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .await;

    matches!(output, Ok(o) if o.status.success())
}

/// Get the number of commits ahead and behind relative to main.
async fn get_ahead_behind(repo: &Path, branch: &str) -> (i32, i32) {
    // Try both 'main' and 'master' as the base branch
    let base_branches = ["main", "master"];

    for base in base_branches {
        let output = super::git_output(
            repo,
            &[
                "rev-list",
                "--left-right",
                "--count",
                &format!("{}...{}", base, branch),
            ],
        )
        .await;

        if let Ok(output) = output {
            if output.status.success() {
                let stdout = String::from_utf8_lossy(&output.stdout);
                let parts: Vec<&str> = stdout.trim().split('\t').collect();
                if parts.len() == 2 {
                    let behind = parts[0].parse().unwrap_or(0);
                    let ahead = parts[1].parse().unwrap_or(0);
                    return (ahead, behind);
                }
            }
        }
    }

    (0, 0)
}

/// Check if the repository has uncommitted changes.
async fn check_dirty(repo: &Path) -> bool {
    let output = super::git_output(repo, &["status", "--porcelain"]).await;

    match output {
        Ok(o) => !o.stdout.is_empty(),
        Err(_) => false,
    }
}


// ============================================================================
// The Git panel's routes
//
// Everything below shells out to the real `git` binary. There is deliberately
// no git library here: the send path has to honour the keys and the
// credential helper (`credential.helper`) the user's own setup already carries,
// and libgit2 — so git2, nodegit and simple-git with it — never consults the
// credential helper at all (bw-8dp8).
// ============================================================================

/// A route's refusal: the code to answer with, and what to say.
///
/// Kept as a code and a string rather than a built response so that `?` can
/// carry it out of a called function without hauling a whole `Response` through every
/// `Result` on the way.
#[derive(Debug)]
pub struct Refused {
    code: StatusCode,
    said: String,
    /// Set only on the one refusal an SSH key passphrase could clear. The
    /// panel reads it to know that asking is worth offering; nothing else in
    /// the answer changes, and git's own words still lead.
    a_key_could_fix_it: bool,
    /// Set only when the folder has no repository at all. The panel reads it
    /// to offer to make one instead of drawing controls that cannot work.
    not_a_repository: bool,
    /// Set only when the folder itself has been removed, as a chat's worktree is once
    /// it is deleted. The panel offers to bring it back instead.
    folder_missing: bool,
}

impl Refused {
    /// What was said, for a caller that reports it in its own words.
    pub(crate) fn said(&self) -> &str {
        &self.said
    }

    /// The ordinary refusal: a code and git's own words.
    pub(crate) fn new(code: StatusCode, said: impl Into<String>) -> Self {
        Refused {
            code,
            said: said.into(),
            a_key_could_fix_it: false,
            not_a_repository: false,
            folder_missing: false,
        }
    }

    /// The folder has no repository. git's own words still lead; the mark is
    /// what lets the panel tell this apart from every other refusal.
    fn not_a_repository(said: impl Into<String>) -> Self {
        Refused {
            code: StatusCode::UNPROCESSABLE_ENTITY,
            said: said.into(),
            a_key_could_fix_it: false,
            not_a_repository: true,
            folder_missing: false,
        }
    }

    /// The refusal a locked SSH key could clear, told apart so the panel can
    /// offer to ask for the passphrase instead of leaving a dead end.
    fn wants_a_key(said: impl Into<String>) -> Self {
        Refused {
            code: StatusCode::UNAUTHORIZED,
            said: said.into(),
            a_key_could_fix_it: true,
            not_a_repository: false,
            folder_missing: false,
        }
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        let mut body = serde_json::json!({ "error": self.said });
        if self.a_key_could_fix_it {
            // Only ever present when true, so a reader of the answer cannot
            // mistake its absence for a considered "no".
            body["needsPassphrase"] = serde_json::Value::Bool(true);
        }
        if self.not_a_repository {
            body["notARepository"] = serde_json::Value::Bool(true);
        }
        if self.folder_missing {
            body["folderMissing"] = serde_json::Value::Bool(true);
        }
        (self.code, Json(body)).into_response()
    }
}

/// Either the answer or the refusal; axum turns whichever arrives into the
/// response, so a handler can hand back the first one it reaches.
pub type Answer = Result<Response, Refused>;

// ----------------------------------------------------------------------------
// Requests turned away before a handler runs
// ----------------------------------------------------------------------------

/// A request body, refused the way everything else in this file is refused.
///
/// Plain `Json` answers a body it cannot read with axum's own plain text, so a
/// malformed body, a missing `path` or the wrong content type reached the panel
/// as a bare status line — "Unprocessable Entity", with nothing about why —
/// while every refusal the routes themselves make carries `{ error }`. This is
/// `Json` with its rejection turned into a [`Refused`], so a request turned
/// away before a handler ever runs reads exactly like one git turned away
/// (bw-8dp8.8).
pub struct GitJson<T>(pub T);

#[axum::async_trait]
impl<S, T> FromRequest<S> for GitJson<T>
where
    S: Send + Sync,
    Json<T>: FromRequest<S, Rejection = JsonRejection>,
{
    type Rejection = Refused;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        Json::<T>::from_request(request, state)
            .await
            .map(|Json(body)| GitJson(body))
            // axum's own words for what was wrong with the request, kept as it
            // wrote them for the same reason git's are kept: they are the
            // reason, and the status it chose is the right one to answer with.
            .map_err(|turned_away| Refused::new(turned_away.status(), turned_away.body_text()))
    }
}

/// Query parameters, refused the same way — the read routes' half of
/// [`GitJson`]. `?path=` left off used to answer plain text as well.
pub struct GitQuery<T>(pub T);

#[axum::async_trait]
impl<S, T> FromRequestParts<S> for GitQuery<T>
where
    S: Send + Sync,
    Query<T>: FromRequestParts<S, Rejection = QueryRejection>,
{
    type Rejection = Refused;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Query::<T>::from_request_parts(parts, state)
            .await
            .map(|Query(params)| GitQuery(params))
            .map_err(|turned_away| Refused::new(turned_away.status(), turned_away.body_text()))
    }
}

// ----------------------------------------------------------------------------
// One lock per repository
// ----------------------------------------------------------------------------

/// A repository's turn at being written to.
pub struct RepoLock {
    repo: PathBuf,
    turn: Arc<AsyncMutex<()>>,
}

impl RepoLock {
    /// Wait for the lock. The returned guard is kept for as long as the write
    /// lasts.
    pub async fn lock(&self) -> Writing<'_> {
        Writing { repo: &self.repo, _turn: self.turn.lock().await }
    }

    /// The turn if nobody has it, without waiting.
    pub fn try_lock(&self) -> Result<Writing<'_>, tokio::sync::TryLockError> {
        Ok(Writing { repo: &self.repo, _turn: self.turn.try_lock()? })
    }
}

/// A write to a repository, while it lasts.
///
/// When it ends, the cached reads of the repository are dropped
/// (`repository_reads.rs`), so the read that follows a stage or a commit sees
/// it. Said here rather than in each route, so a write route written later
/// cannot forget to.
pub struct Writing<'a> {
    repo: &'a Path,
    _turn: tokio::sync::MutexGuard<'a, ()>,
}

impl Drop for Writing<'_> {
    fn drop(&mut self) {
        super::repository_reads::moved(self.repo);
    }
}

/// The lock each repository waits on, found by its canonical path.
static REPO_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<AsyncMutex<()>>>>> = OnceLock::new();

/// The lock that serializes writes to one repository.
///
/// git serializes its own writes with `.git/index.lock`, so two mutating
/// commands aimed at one repository at the same moment leave the loser dead
/// with `fatal: Unable to create '.git/index.lock': File exists`. Mutating
/// routes queue behind this; the read routes never take it.
///
/// The key is the canonical path, so two spellings of one repository share a
/// lock — and, just as importantly, two different repositories never wait on
/// each other.
pub fn repo_lock(repo: &Path) -> RepoLock {
    let key = repo.canonicalize().unwrap_or_else(|_| repo.to_path_buf());
    let locks = REPO_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut locks = locks.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let turn = Arc::clone(locks.entry(key.clone()).or_insert_with(|| Arc::new(AsyncMutex::new(()))));
    RepoLock { repo: key, turn }
}

// ----------------------------------------------------------------------------
// Talking to git
// ----------------------------------------------------------------------------

/// Check the working directory a route was handed before anything touches it.
pub(crate) fn checked_repo(path: &str) -> Result<PathBuf, Refused> {
    let repo = Path::new(path);

    if let Err(e) = validate_path_security(repo) {
        return Err(Refused::new(StatusCode::FORBIDDEN, e));
    }

    if !repo.exists() {
        return Err(Refused {
            folder_missing: true,
            ..Refused::new(StatusCode::NOT_FOUND, format!("Folder does not exist: {}", path))
        });
    }

    if !repo.is_dir() {
        return Err(Refused::new(
            StatusCode::BAD_REQUEST,
            format!("Path is not a directory: {}", path),
        ));
    }

    Ok(repo.to_path_buf())
}

/// Run git in `repo` and hand back everything it produced.
pub(crate) async fn run_git(repo: &Path, args: &[&str]) -> Result<Output, Refused> {
    super::git_output(repo, args).await.map_err(could_not_run)
}

/// The ssh a remote call is made through, with its asking disabled.
///
/// `GIT_TERMINAL_PROMPT=0` covers the asking git does itself — an HTTPS
/// username and password — and nothing else. The passphrase for an SSH key is
/// asked for by `ssh`, a separate program that never sees that variable. Left
/// alone, an `ssh` that wants a passphrase reads it from whatever terminal the
/// server was started under, and the request waits for an answer nobody in
/// front of the app can give: the very hang `GIT_TERMINAL_PROMPT` was set to
/// prevent, arriving by the door it does not cover. `BatchMode=yes` is ssh's
/// own switch for this — "user interaction such as password prompts and host
/// key confirmation requests will be disabled" — so ssh gives up and says so
/// instead of waiting.
///
/// The user's own ssh command is kept underneath it. `GIT_SSH_COMMAND` beats
/// `core.sshCommand` in git's own order of precedence, so setting the variable
/// blind would quietly discard a `core.sshCommand` somebody is relying on;
/// whichever of the two the setup already carries becomes the thing
/// `BatchMode` is added to, and plain `ssh` only when it carries neither.
async fn ssh_that_cannot_ask(repo: &Path) -> String {
    let from_env = std::env::var("GIT_SSH_COMMAND").ok();
    let from_config = match from_env {
        // Only worth asking the repository when the environment is silent,
        // since the environment would win anyway.
        Some(ref carried) if !carried.trim().is_empty() => None,
        _ => run_git(repo, &["config", "--get", "core.sshCommand"])
            .await
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string()),
    };
    with_batch_mode(from_env, from_config)
}

/// The ssh command to run, given whatever the environment and the repository
/// carry. Split out from the asking so the order of precedence can be read —
/// and tested — without a process-wide environment variable in the way.
fn with_batch_mode(from_env: Option<String>, from_config: Option<String>) -> String {
    let carried = [from_env, from_config]
        .into_iter()
        .flatten()
        .find(|carried| !carried.trim().is_empty());
    format!("{} -o BatchMode=yes", carried.as_deref().unwrap_or("ssh").trim())
}

/// The name the passphrase travels under, from this server to the askpass program ssh
/// runs. An environment variable and never an argument: on Linux a process's
/// command line is readable by anyone on the machine through `/proc`, while
/// its environment is readable only by its own user.
const PASSPHRASE_VARIABLE: &str = "ATELIER_SSH_PASSPHRASE";

/// The askpass program ssh runs to be told the passphrase.
///
/// It holds no secret itself — it reads the one in its environment and writes
/// it out — so the passphrase is never on disk. ssh calls it with the prompt
/// it would have shown as an argument, which is of no interest here.
const ASKPASS_HELPER: &str = r#"#!/bin/sh
# Written by Atelier for one git call and removed when that call ends. The
# passphrase is in this program's environment, never in the file itself.
printf '%s\n' "$ATELIER_SSH_PASSPHRASE"
"#;

/// The askpass helper for a single call, on disk only while this value is alive.
///
/// Dropping it takes the directory and the program inside it away, which is
/// why the call keeps hold of it until git has finished rather than letting it
/// go at the end of the branch that made it.
#[cfg(unix)]
struct AskpassForOneCall {
    /// Removed on drop, taking the program with it.
    _dir: tempfile::TempDir,
    /// What `SSH_ASKPASS` is pointed at.
    program: std::path::PathBuf,
}

/// Write the askpass program into a directory of its own, readable by nobody else.
#[cfg(unix)]
fn askpass_for_one_call() -> std::io::Result<AskpassForOneCall> {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::Builder::new().prefix("atelier-askpass-").tempdir()?;
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;

    let program = dir.path().join("askpass");
    std::fs::write(&program, ASKPASS_HELPER)?;
    // Owner only, and executable because ssh runs it as a program.
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700))?;

    Ok(AskpassForOneCall { _dir: dir, program })
}

/// Run a git command that talks to the shared copy.
///
/// Everything added to the environment is there to keep the call from stopping
/// at a prompt this server has no terminal to answer. `GIT_TERMINAL_PROMPT=0`
/// covers git's own asking either way; what happens to ssh's asking depends on
/// whether a passphrase came with the request, and the two are exclusive:
///
/// * With no passphrase, ssh is run so it cannot ask at all
///   (`BatchMode=yes`), and a locked key comes back as a refusal.
/// * With one, ssh is given an askpass program to ask instead of a terminal, forced with
///   `SSH_ASKPASS_REQUIRE=force` so that a terminal is never preferred to it.
///   `BatchMode` must *not* be set here: it disables the asking altogether,
///   askpass program included, and the passphrase would never be reached for.
///
/// Neither can hang. The askpass program answers the moment it is asked, and a wrong
/// passphrase ends in ssh giving up rather than asking a human again.
///
/// Everything else — the SSH keys, ssh-agent, the credential helper, the whole
/// gitconfig — is inherited untouched, which is the entire reason this shells
/// out to git. Nothing about the passphrase outlives the call: it is never
/// written down, never logged, and the askpass program it was read by has been removed as soon
/// as git returns.
///
/// The call runs on a task of its own rather than inside the request that
/// asked for it. A browser that gives up — its own deadline, a reload, a shut
/// tab — leaves axum to drop the handler, and everything the handler was
/// awaiting goes with it. Awaited here, that took a `git push` down mid-send:
/// the pipes it was writing its progress to closed underneath it, git died
/// partway through, the shared copy never moved, and nothing anywhere said why
/// (bw-8qrr.1). Detached, the push finishes whatever the user does, and the
/// next look at the repository finds the work arrived.
async fn run_git_remote(
    repo: &Path,
    args: &[&str],
    passphrase: Option<&str>,
) -> Result<Output, Refused> {
    let mut running = super::git_command(repo).map_err(could_not_run)?;
    running
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0");

    // Kept alive until git has finished; dropping it takes the askpass program off disk. It
    // travels into the task below for exactly that reason: its life is git's,
    // not the request's.
    let askpass = match passphrase {
        None => {
            running.env("GIT_SSH_COMMAND", ssh_that_cannot_ask(repo).await);
            None
        }
        Some(secret) => {
            let askpass = askpass_when_one_is_supplied()?;
            // The ssh command itself is left alone in this branch, so a
            // `GIT_SSH_COMMAND` or `core.sshCommand` the setup carries is the
            // one git runs, exactly as it would be outside the app.
            running
                .env("SSH_ASKPASS", &askpass.program)
                .env("SSH_ASKPASS_REQUIRE", "force")
                .env(PASSPHRASE_VARIABLE, secret);
            Some(askpass)
        }
    };

    let ran = tokio::spawn(async move {
        let _askpass = askpass;
        running.output().await
    });

    match ran.await {
        Ok(spoke) => spoke.map_err(could_not_run),
        // The task itself fell over, which is nothing git did. Said as plainly
        // as a git that could not be started at all.
        Err(gone) => Err(could_not_run(std::io::Error::other(gone))),
    }
}

/// The askpass program, or a refusal saying plainly that this platform has no way to
/// hand ssh a passphrase — better than accepting one and quietly ignoring it.
#[cfg(unix)]
fn askpass_when_one_is_supplied() -> Result<AskpassForOneCall, Refused> {
    askpass_for_one_call().map_err(|e| {
        Refused::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Could not create the SSH askpass helper: {}", e),
        )
    })
}

#[cfg(not(unix))]
fn askpass_when_one_is_supplied() -> Result<(), Refused> {
    Err(Refused::new(
        StatusCode::NOT_IMPLEMENTED,
        "Unlocking an SSH key from the app is not supported on this platform yet. \
         Load the key into ssh-agent and try again.",
    ))
}

/// git could not be started at all — a missing binary, not a git refusal.
fn could_not_run(e: std::io::Error) -> Refused {
    Refused::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        format!("Could not run git: {}", e),
    )
}

/// git's own words, verbatim and untruncated.
///
/// A rejected push or a merge conflict is only useful to read if it arrives in
/// the words git chose, so nothing here summarizes, trims or rewrites stderr.
/// Some refusals — `git commit` with nothing staged is the everyday one — say
/// their piece on stdout instead, so that is the fallback.
fn git_said_no(output: &Output) -> Refused {
    let mut said = String::from_utf8_lossy(&output.stderr).into_owned();
    if said.is_empty() {
        said = String::from_utf8_lossy(&output.stdout).into_owned();
    }
    if said.is_empty() {
        said = format!("git exited with {}", output.status);
    }
    if a_key_could_fix_it(&said) {
        return Refused::wants_a_key(said);
    }
    Refused::new(StatusCode::UNPROCESSABLE_ENTITY, said)
}

/// Whether a passphrase is worth offering for what ssh just said.
///
/// ssh turns a call away with the same sentence whether the key is locked,
/// missing, or simply not one the other end accepts: `Permission denied
/// (publickey)`, with nothing in its output separating the three. So this is
/// not a claim that a passphrase is what is wanted — it is the one refusal a
/// passphrase *could* clear, which is why the panel offers to ask rather than
/// announcing why the call failed. The second sentence is ssh's own answer to
/// a passphrase that was wrong, which is the same offer a second time.
///
/// Deliberately narrow. An HTTPS remote that answers `Authentication failed`
/// is not an SSH key and no passphrase will help it, so it is left to be shown
/// as the plain refusal it is.
fn a_key_could_fix_it(said: &str) -> bool {
    said.contains("Permission denied (publickey")
        || said.contains("incorrect passphrase supplied to decrypt private key")
}

/// Pass the output on, or turn a nonzero exit into git's own refusal.
pub(crate) fn spoke_or_refused(output: Output) -> Result<Output, Refused> {
    if output.status.success() {
        Ok(output)
    } else {
        Err(git_said_no(&output))
    }
}

/// Everything git printed, stdout first, then stderr — where the interesting
/// half of a fetch or a push lives.
fn everything_git_printed(output: &Output) -> String {
    let mut said = String::from_utf8_lossy(&output.stdout).into_owned();
    let complaint = String::from_utf8_lossy(&output.stderr);
    if !complaint.is_empty() {
        if !said.is_empty() && !said.ends_with('\n') {
            said.push('\n');
        }
        said.push_str(&complaint);
    }
    said
}

/// `{ ok: true }`, the answer the routes that only do a thing give back.
fn did_it() -> Response {
    Json(serde_json::json!({ "ok": true })).into_response()
}

/// Whether this repository has any commits yet.
async fn has_commits(repo: &Path) -> bool {
    matches!(
        run_git(repo, &["rev-parse", "--verify", "--quiet", "HEAD"]).await,
        Ok(o) if o.status.success()
    )
}

/// Whether `at` is inside a repository at all.
///
/// Asked of git rather than read off its refusal: the sentence is translated
/// with the user's locale, and the exit code alone does not say why.
async fn is_a_repository(at: &Path) -> bool {
    matches!(
        run_git(at, &["rev-parse", "--git-dir"]).await,
        Ok(o) if o.status.success()
    )
}

/// A read git answered, or the refusal it earned — marked as no repository at
/// all when that is why, so a screen offering worktrees or branches can leave
/// them out rather than print git's complaint.
async fn read_or_not_a_repository(at: &Path, output: Output) -> Result<Output, Refused> {
    if !output.status.success() && !is_a_repository(at).await {
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        return Err(Refused::not_a_repository(said));
    }
    spoke_or_refused(output)
}

// ----------------------------------------------------------------------------
// POST /api/git/init
// ----------------------------------------------------------------------------

/// Request body for making a repository.
#[derive(Deserialize)]
pub struct InitRequest {
    /// Absolute path of the folder to make a repository in.
    pub path: String,
}

/// Make a repository in a folder that has none.
///
/// Refused for a folder already inside one: `git init` there would either do
/// nothing or nest a second repository inside the first, and the panel only
/// offers this where there is no repository.
///
/// # Endpoint
///
/// `POST /api/git/init` — `{ path }`
pub async fn init(GitJson(body): GitJson<InitRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    if is_a_repository(&repo).await {
        return Err(Refused::new(
            StatusCode::CONFLICT,
            "This folder is already in a Git repository.",
        ));
    }
    spoke_or_refused(run_git(&repo, &["init"]).await?)?;
    Ok(did_it())
}

// ----------------------------------------------------------------------------
// GET /api/git/status
// ----------------------------------------------------------------------------

/// Query parameters for the routes that only need to be told which repository.
#[derive(Deserialize)]
pub struct PathParams {
    /// Absolute working directory of the repository.
    pub path: String,
}

/// Query parameters for the status of a repository.
#[derive(Deserialize)]
pub struct StatusParams {
    /// Absolute working directory of the repository.
    pub path: String,
    /// Set by a reader who asked for this themselves, a refresh or the read
    /// after a write, and so is owed a new run of git rather than the answer
    /// another window was just given.
    #[serde(default)]
    pub fresh: bool,
}

/// One file git has something to say about.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    /// Path relative to the repository root.
    pub path: String,
    /// One of `modified`, `added`, `deleted`, `renamed`, `typechange`.
    pub status: String,
    /// Where a renamed file came from; `null` for everything else.
    #[serde(rename = "origPath")]
    pub orig_path: Option<String>,
}

/// A file named and nothing more — untracked and conflicted files.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct NamedPath {
    /// Path relative to the repository root.
    pub path: String,
}

/// What a project has changed.
#[derive(Serialize, Debug, Default)]
pub struct StatusResponse {
    /// The line of work this is on, or the short commit when HEAD is detached.
    pub branch: String,
    /// The shared copy this branch follows, if it follows one.
    pub upstream: Option<String>,
    /// The branch a push would actually write to, when a repository is set up
    /// so that is not the one above. `null` whenever the two agree, which is
    /// nearly always, and then there is nothing extra to draw.
    #[serde(rename = "pushTo")]
    pub push_to: Option<String>,
    /// Commits a push would send: measured against `push_to` when there is
    /// one, and against the upstream otherwise.
    pub ahead: i32,
    /// Commits the upstream has that this branch does not — what a pull would
    /// bring. Always measured against the upstream, which is where a pull
    /// reads from however a push is routed.
    pub behind: i32,
    /// Whether HEAD is sitting on a commit rather than a branch.
    pub detached: bool,
    /// Files picked to be saved.
    pub staged: Vec<ChangedFile>,
    /// Files changed but not picked.
    pub unstaged: Vec<ChangedFile>,
    /// Files git has never been told about.
    pub untracked: Vec<NamedPath>,
    /// Files a merge left unresolved.
    pub conflicted: Vec<NamedPath>,
    /// Whether the repository has anywhere to fetch from or push to.
    #[serde(rename = "hasRemote")]
    pub has_remote: bool,
    /// Whether anything has been committed yet.
    #[serde(rename = "hasCommits")]
    pub has_commits: bool,
    /// How many stashes are put away.
    pub stashes: u32,
    /// What the repository is in the middle of: `merge`, `rebase`,
    /// `cherry-pick` or `revert`. `null` when it is in the middle of nothing.
    pub operation: Option<&'static str>,
}

/// The word for one of git's status letters, or `None` when the letter means
/// "nothing happened on this side" (`.`) or "unmerged" (`U`, which arrives as
/// its own `u` record instead).
fn status_word(letter: u8) -> Option<&'static str> {
    match letter {
        b'M' => Some("modified"),
        b'T' => Some("typechange"),
        b'A' => Some("added"),
        b'D' => Some("deleted"),
        // Copy detection is off in `git status` unless the user enables it,
        // and a copy carries an original path exactly as a rename does, so it
        // is reported with the same word rather than inventing a new one.
        b'R' | b'C' => Some("renamed"),
        _ => None,
    }
}

/// Pull the status letters and the path out of a changed-entry record, given
/// how many space-separated fields sit in front of the path.
fn entry_fields(record: &str, before_path: usize) -> Option<(&str, &str)> {
    let mut fields = record.splitn(before_path + 1, ' ');
    fields.next()?; // the record kind
    let letters = fields.next()?;
    for _ in 2..before_path {
        fields.next()?;
    }
    Some((letters, fields.next()?))
}

/// File the entry under the side or sides it belongs to.
fn file_it(status: &mut StatusResponse, letters: &str, path: &str, came_from: Option<String>) {
    let mut letters = letters.bytes();
    let picked = letters.next().unwrap_or(b'.');
    let loose = letters.next().unwrap_or(b'.');

    if let Some(word) = status_word(picked) {
        status.staged.push(ChangedFile {
            path: path.to_string(),
            status: word.to_string(),
            orig_path: came_from,
        });
    }
    if let Some(word) = status_word(loose) {
        // A rename is recorded in the index; a change on top of it in the
        // working tree is only a change to the new path, so it carries no
        // original path of its own.
        status.unstaged.push(ChangedFile {
            path: path.to_string(),
            status: word.to_string(),
            orig_path: None,
        });
    }
}

/// Read `git status --porcelain=v2 -z --branch --untracked-files=all`.
///
/// The framing is the part that bites: records are terminated by NUL, not by
/// newline, and a rename (`2`) record spends TWO of them — the entry, and then
/// the path the file came from. Reading this a line at a time loses the
/// original path and then mistakes it for an entry of its own.
pub fn read_porcelain_v2(raw: &[u8]) -> StatusResponse {
    let mut status = StatusResponse::default();
    let mut head_commit = String::new();

    let records: Vec<String> = raw
        .split(|byte| *byte == 0)
        .map(|record| String::from_utf8_lossy(record).into_owned())
        .collect();

    let mut at = 0;
    while at < records.len() {
        let record = &records[at];
        at += 1;
        if record.is_empty() {
            continue;
        }

        if let Some(header) = record.strip_prefix("# ") {
            if let Some(oid) = header.strip_prefix("branch.oid ") {
                head_commit = oid.to_string();
            } else if let Some(head) = header.strip_prefix("branch.head ") {
                if head == "(detached)" {
                    status.detached = true;
                } else {
                    status.branch = head.to_string();
                }
            } else if let Some(upstream) = header.strip_prefix("branch.upstream ") {
                status.upstream = Some(upstream.to_string());
            } else if let Some(gap) = header.strip_prefix("branch.ab ") {
                let mut counts = gap.split_whitespace();
                status.ahead = counts
                    .next()
                    .and_then(|c| c.strip_prefix('+'))
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0);
                status.behind = counts
                    .next()
                    .and_then(|c| c.strip_prefix('-'))
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0);
            }
            continue;
        }

        match record.as_bytes()[0] {
            // `1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>`
            b'1' => {
                if let Some((letters, path)) = entry_fields(record, 8) {
                    let (letters, path) = (letters.to_string(), path.to_string());
                    file_it(&mut status, &letters, &path, None);
                }
            }
            // `2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path>`, and
            // then the path it came from, in the very next record.
            b'2' => {
                let came_from = records.get(at).cloned();
                at += 1;
                if let Some((letters, path)) = entry_fields(record, 9) {
                    let (letters, path) = (letters.to_string(), path.to_string());
                    file_it(&mut status, &letters, &path, came_from);
                }
            }
            // `u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>`
            b'u' => {
                if let Some((_, path)) = entry_fields(record, 10) {
                    status.conflicted.push(NamedPath { path: path.to_string() });
                }
            }
            b'?' => {
                if let Some(path) = record.strip_prefix("? ") {
                    status.untracked.push(NamedPath { path: path.to_string() });
                }
            }
            // `!` is an ignored file; this route never asks for those.
            _ => {}
        }
    }

    // Detached HEAD has no branch to name, so it is named by its commit.
    if status.detached && status.branch.is_empty() {
        status.branch = head_commit.chars().take(7).collect();
    }

    status
}

/// What a project has changed.
///
/// # Endpoint
///
/// `GET /api/git/status?path=...&fresh=true`
pub async fn status(GitQuery(params): GitQuery<StatusParams>) -> Answer {
    let repo = checked_repo(&params.path)?;
    super::repository_reads::shared(&repo, STATUS, params.fresh, || read_status(&repo)).await
}

/// The cache key for a repository's status (`repository_reads.rs`).
pub(super) const STATUS: &str = "status";

/// The status of `repo` as it goes on the wire, read now. For the watcher on
/// the git directory, which reads it to tell a repository that changed from
/// one that was only written to (`git_watch.rs`); every window is then given
/// this same answer rather than running git for itself.
///
/// With it, whether the user found it changed and told the windows itself.
pub(super) async fn status_now(repo: &Path) -> Result<(axum::body::Bytes, bool), Refused> {
    super::repository_reads::shared_bytes(repo, STATUS, true, || read_status(repo)).await
}

/// [`status_now`], or the answer somebody was just given.
pub(super) async fn status_cached(repo: &Path) -> Result<(axum::body::Bytes, bool), Refused> {
    super::repository_reads::shared_bytes(repo, STATUS, false, || read_status(repo)).await
}

/// Ask git for the status. Every caller goes through the shared reader.
async fn read_status(repo: &Path) -> Answer {
    let output = run_git(
        repo,
        &[
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--untracked-files=all",
        ],
    )
    .await?;
    if !output.status.success() && !is_a_repository(repo).await {
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        return Err(Refused::not_a_repository(said));
    }
    let output = spoke_or_refused(output)?;
    let mut status = read_porcelain_v2(&output.stdout);
    if let Some((sent_to, ahead)) = ahead_of_where_a_push_goes(repo).await {
        status.ahead = ahead;
        status.push_to = Some(sent_to);
    }
    status.has_remote = has_remote(repo).await;
    status.has_commits = has_commits(repo).await;
    status.stashes = how_many_stashes(repo).await;
    status.operation = operation_under_way(repo).await;
    Ok(Json(status).into_response())
}

/// Whether any remote is set up.
async fn has_remote(repo: &Path) -> bool {
    matches!(
        run_git(repo, &["remote"]).await,
        Ok(o) if o.status.success() && !o.stdout.iter().all(u8::is_ascii_whitespace)
    )
}

/// What the repository is in the middle of, read off the files git leaves in
/// its own directory while it waits to be told to go on or give up.
async fn operation_under_way(repo: &Path) -> Option<&'static str> {
    let named = run_git(repo, &["rev-parse", "--absolute-git-dir"]).await.ok()?;
    if !named.status.success() {
        return None;
    }
    let git_dir = PathBuf::from(String::from_utf8_lossy(&named.stdout).trim());
    if git_dir.join("rebase-merge").exists() || git_dir.join("rebase-apply").exists() {
        Some("rebase")
    } else if git_dir.join("MERGE_HEAD").exists() {
        Some("merge")
    } else if git_dir.join("CHERRY_PICK_HEAD").exists() {
        Some("cherry-pick")
    } else if git_dir.join("REVERT_HEAD").exists() {
        Some("revert")
    } else {
        None
    }
}

// ----------------------------------------------------------------------------
// POST /api/git/resolve, POST /api/git/operation
// ----------------------------------------------------------------------------

/// Request body for settling conflicted files in favour of one side.
#[derive(Deserialize)]
pub struct ResolveRequest {
    /// Absolute working directory of the repository.
    pub path: String,
    /// Conflicted paths relative to the repository root.
    pub files: Vec<String>,
    /// `ours` or `theirs`.
    pub side: String,
}

/// Settle conflicted files by taking one side whole, and mark them resolved.
///
/// A side that deleted the file has nothing to check out, so taking that side
/// means the file goes: git's index stage 2 is ours and 3 is theirs, and a
/// missing stage is how git records "deleted on that side".
///
/// # Endpoint
///
/// `POST /api/git/resolve` — `{ path, files, side }`
pub async fn resolve(GitJson(body): GitJson<ResolveRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;
    let (switch, stage) = match body.side.as_str() {
        "ours" => ("--ours", "2"),
        "theirs" => ("--theirs", "3"),
        _ => {
            return Err(Refused::new(
                StatusCode::BAD_REQUEST,
                "side must be ours or theirs",
            ))
        }
    };
    if body.files.is_empty() {
        return Err(Refused::new(
            StatusCode::BAD_REQUEST,
            "No files were named".to_string(),
        ));
    }

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    // One git for the whole list, then one per verb, however many files were
    // named. Once per file was three launches each, and a merge that
    // conflicts in a few hundred files spent the folder's launch budget.
    let named: Vec<&str> = body.files.iter().map(String::as_str).collect();
    let mut on_that_side: HashSet<String> = HashSet::new();
    for batch in in_batches(&named) {
        let mut args = vec!["ls-files", "-u", "-z", "--"];
        args.extend_from_slice(batch);
        let unmerged = spoke_or_refused(run_git(&repo, &args).await?)?;
        // `<mode> <object> <stage>\t<path>`, one record per stage present.
        for record in String::from_utf8_lossy(&unmerged.stdout).split('\0') {
            if let Some((meta, path)) = record.split_once('\t') {
                if meta.split(' ').nth(2) == Some(stage) {
                    on_that_side.insert(path.to_string());
                }
            }
        }
    }
    let (kept, gone): (Vec<&str>, Vec<&str>) =
        named.iter().partition(|file| on_that_side.contains(**file));
    for batch in in_batches(&kept) {
        let mut args = vec!["checkout", switch, "--"];
        args.extend_from_slice(batch);
        spoke_or_refused(run_git(&repo, &args).await?)?;
        let mut args = vec!["add", "--"];
        args.extend_from_slice(batch);
        spoke_or_refused(run_git(&repo, &args).await?)?;
    }
    for batch in in_batches(&gone) {
        let mut args = vec!["rm", "-f", "-q", "--"];
        args.extend_from_slice(batch);
        spoke_or_refused(run_git(&repo, &args).await?)?;
    }
    Ok(did_it())
}

/// How many bytes of paths one git command line carries at most. Linux
/// refuses a command line past about 2 MB in all, so a list of paths longer
/// than this is given to git over several runs rather than failing whole.
const PATHS_PER_LAUNCH: usize = 256 * 1024;

/// `paths` cut into runs that each fit on one command line.
fn in_batches<'a>(paths: &'a [&'a str]) -> Vec<&'a [&'a str]> {
    let mut batches = Vec::new();
    let (mut start, mut size) = (0, 0);
    for (at, path) in paths.iter().enumerate() {
        if at > start && size + path.len() + 1 > PATHS_PER_LAUNCH {
            batches.push(&paths[start..at]);
            (start, size) = (at, 0);
        }
        size += path.len() + 1;
    }
    if start < paths.len() {
        batches.push(&paths[start..]);
    }
    batches
}

/// Request body for ending whatever the repository is in the middle of.
#[derive(Deserialize)]
pub struct OperationRequest {
    /// Absolute working directory of the repository.
    pub path: String,
    /// `abort` gives it up; `continue` goes on once the conflicts are settled.
    pub action: String,
}

/// Give up, or go on with, the merge, rebase, cherry-pick or revert under way.
///
/// # Endpoint
///
/// `POST /api/git/operation` — `{ path, action }`
pub async fn operation(GitJson(body): GitJson<OperationRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;
    let flag = match body.action.as_str() {
        "abort" => "--abort",
        "continue" => "--continue",
        _ => {
            return Err(Refused::new(
                StatusCode::BAD_REQUEST,
                "action must be abort or continue",
            ))
        }
    };

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    let Some(under_way) = operation_under_way(&repo).await else {
        return Err(Refused::new(
            StatusCode::CONFLICT,
            "No merge or rebase is in progress.",
        ));
    };
    // Going on writes a commit, and git would open an editor for its message.
    // Nobody is at a terminal to answer one, so the message it already has
    // stands.
    spoke_or_refused(
        run_git(&repo, &["-c", "core.editor=true", under_way, flag]).await?,
    )?;
    Ok(did_it())
}

/// How many stashes the repository holds; none when it cannot be read.
async fn how_many_stashes(repo: &Path) -> u32 {
    match run_git(repo, &["stash", "list", "--format=%H"]).await {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter(|line| !line.is_empty())
            .count() as u32,
        _ => 0,
    }
}

// ----------------------------------------------------------------------------
// POST /api/git/stash
// ----------------------------------------------------------------------------

/// Request body for putting changes away and bringing them back.
#[derive(Deserialize)]
pub struct StashRequest {
    /// Absolute working directory of the repository.
    pub path: String,
    /// Bring the newest stash back rather than making one.
    #[serde(default)]
    pub pop: bool,
}

/// Put every change away, untracked files included, or bring the newest
/// stash back.
///
/// # Endpoint
///
/// `POST /api/git/stash` — `{ path, pop? }`
pub async fn stash(GitJson(body): GitJson<StashRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    let args: &[&str] = if body.pop {
        &["stash", "pop"]
    } else {
        &["stash", "push", "--include-untracked"]
    };
    spoke_or_refused(run_git(&repo, args).await?)?;
    Ok(did_it())
}

// ----------------------------------------------------------------------------
// POST /api/git/remote
// ----------------------------------------------------------------------------

/// Request body for giving a repository a remote.
#[derive(Deserialize)]
pub struct RemoteRequest {
    /// Absolute working directory of the repository.
    pub path: String,
    /// Where the remote lives.
    pub url: String,
    /// What to call it. `origin` when left out.
    #[serde(default)]
    pub name: Option<String>,
}

/// Give the repository a remote to fetch from and push to.
///
/// # Endpoint
///
/// `POST /api/git/remote` — `{ path, url, name? }`
pub async fn add_remote(GitJson(body): GitJson<RemoteRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;
    let url = body.url.trim();
    let name = body.name.as_deref().map(str::trim).unwrap_or("origin");
    if url.is_empty() {
        return Err(Refused::new(StatusCode::BAD_REQUEST, "Enter a remote URL."));
    }
    not_a_switch("remote URL", url)?;
    not_a_switch("remote name", name)?;

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    spoke_or_refused(run_git(&repo, &["remote", "add", name, url]).await?)?;
    Ok(did_it())
}

// ----------------------------------------------------------------------------
// POST /api/git/stage, POST /api/git/unstage
// ----------------------------------------------------------------------------

/// Request body for the routes that pick files up and put them back.
#[derive(Deserialize)]
pub struct FilesRequest {
    /// Absolute working directory of the repository.
    pub path: String,
    /// Paths relative to the repository root.
    ///
    /// Empty is only allowed when `all` is set. Left empty without it, the
    /// call is refused rather than quietly doing nothing (bw-8dp8.1).
    #[serde(default)]
    pub files: Vec<String>,
    /// Everything the repository has, rather than the files named.
    ///
    /// The panel's bulk buttons (bw-8nwh.3). A flag rather than the caller
    /// sending every path it happens to have drawn, because the panel's list
    /// is as old as its last read and the repository is not: a stage-all built
    /// from stale paths stages the wrong set and says nothing about it.
    #[serde(default)]
    pub all: bool,
    /// Discard only: the files are picked up, and both the index and the
    /// working tree go back to the last commit.
    #[serde(default)]
    pub staged: bool,
}

/// Pick files to be saved.
///
/// # Endpoint
///
/// `POST /api/git/stage` — `{ path, files?, all? }`
///
/// `all` is `git add -A`: everything changed, everything new, and every
/// deletion, which is what the panel's "Stage all" means.
pub async fn stage(GitJson(body): GitJson<FilesRequest>) -> Answer {
    change_the_index(body, &["add", "--"], &["add", "-A"]).await
}

/// Put picked files back.
///
/// # Endpoint
///
/// `POST /api/git/unstage` — `{ path, files?, all? }`
///
/// `all` is `git reset -q`, not `git restore --staged -- .`, because a
/// repository with nothing saved in it yet has no HEAD for `restore` to read
/// and it dies with `fatal: could not resolve HEAD`. `reset` puts the index
/// back in both repositories, and a project whose first commit has not been
/// made is exactly the one somebody is most likely to be picking files in and
/// out of.
pub async fn unstage(GitJson(body): GitJson<FilesRequest>) -> Answer {
    change_the_index(body, &["restore", "--staged", "--"], &["reset", "-q"]).await
}

/// Run `verb` over the named files, or `sweep` over the whole repository.
async fn change_the_index(body: FilesRequest, verb: &[&str], sweep: &[&str]) -> Answer {
    let repo = checked_repo(&body.path)?;

    // `git add --` with nothing after it succeeds and does nothing, which
    // would read back as a stage that worked. Say what happened instead.
    if !body.all && body.files.is_empty() {
        return Err(Refused::new(
            StatusCode::BAD_REQUEST,
            "No files were named".to_string(),
        ));
    }

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    if body.all {
        spoke_or_refused(run_git(&repo, sweep).await?)?;
        return Ok(did_it());
    }
    let named: Vec<&str> = body.files.iter().map(String::as_str).collect();
    for batch in in_batches(&named) {
        let mut args: Vec<&str> = verb.to_vec();
        args.extend_from_slice(batch);
        spoke_or_refused(run_git(&repo, &args).await?)?;
    }
    Ok(did_it())
}

// ----------------------------------------------------------------------------
// POST /api/git/discard, POST /api/git/remove
// ----------------------------------------------------------------------------

/// Which of the named paths git already knows about.
///
/// `git ls-files -- <paths>` answers with the ones that are in the index, so
/// the rest are files git has never been told about. The two halves are undone
/// by different commands — `restore` puts a tracked file back, and only
/// `clean` deletes an untracked one — and asking git which is which beats
/// trusting whichever group the panel happened to draw the row in.
async fn the_tracked_ones(repo: &Path, files: &[String]) -> Result<HashSet<String>, Refused> {
    let named: Vec<&str> = files.iter().map(String::as_str).collect();
    let mut tracked = HashSet::new();
    for batch in in_batches(&named) {
        let mut args: Vec<&str> = vec!["ls-files", "-z", "--"];
        args.extend_from_slice(batch);
        let listed = spoke_or_refused(run_git(repo, &args).await?)?;
        tracked.extend(
            String::from_utf8_lossy(&listed.stdout)
                .split('\0')
                .filter(|line| !line.is_empty())
                .map(str::to_string),
        );
    }
    Ok(tracked)
}

/// Discard what has been changed and not saved.
///
/// # Endpoint
///
/// `POST /api/git/discard` — `{ path, files?, all? }`
///
/// The destructive one. What it undoes is lost: git does not store a working
/// tree edit that was never staged, so the panel asks before it calls this and
/// this does exactly what it was asked and no more.
///
/// With files named, each is put back the way its own state needs. A tracked
/// file is restored in the working tree **from the index**, not from HEAD, and
/// the index is left alone: a file that was changed, picked up, and then
/// changed again is in both groups at once, and the row being discarded is the
/// one in "Not staged", so only that half may go. `--source=HEAD` here would
/// quietly discard the picked-up half as well. For a file that is not
/// picked up the index holds HEAD's copy anyway, so the ordinary case is the
/// same either way. An untracked file is deleted.
///
/// With `all`, everything tracked goes back to HEAD — index and working tree
/// both — and every untracked file is removed. **Ignored files are kept**:
/// `git clean -fd` without `-x` leaves them, and the difference matters,
/// because `-x` is what deletes somebody's `.env`, their `node_modules` and
/// their build. "Discard all" means the changes, never the things git was told
/// to look away from.
pub async fn discard(GitJson(body): GitJson<FilesRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;

    if !body.all && body.files.is_empty() {
        return Err(Refused::new(
            StatusCode::BAD_REQUEST,
            "No files were named".to_string(),
        ));
    }

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    if body.all {
        // A repository with no commits has no HEAD to go back to; putting the
        // index back and sweeping up leaves it as empty as it started.
        if has_commits(&repo).await {
            spoke_or_refused(
                run_git(
                    &repo,
                    &["restore", "--worktree", "--staged", "--source=HEAD", "--", "."],
                )
                .await?,
            )?;
        } else {
            spoke_or_refused(run_git(&repo, &["reset", "-q"]).await?)?;
        }
        spoke_or_refused(run_git(&repo, &["clean", "-fdq"]).await?)?;
        return Ok(did_it());
    }

    if body.staged {
        return discard_staged(&repo, &body.files).await;
    }

    let tracked = the_tracked_ones(&repo, &body.files).await?;
    let untracked: Vec<&str> = body
        .files
        .iter()
        .map(String::as_str)
        .filter(|named| !tracked.contains(*named))
        .collect();
    let mut tracked: Vec<&str> = tracked.iter().map(String::as_str).collect();
    tracked.sort_unstable();

    for batch in in_batches(&tracked) {
        let mut args: Vec<&str> = vec!["restore", "--worktree", "--"];
        args.extend_from_slice(batch);
        spoke_or_refused(run_git(&repo, &args).await?)?;
    }
    for batch in in_batches(&untracked) {
        spoke_or_refused(clean_away(&repo, batch).await?)?;
    }

    Ok(did_it())
}

/// Put picked-up files back to the last commit, index and working tree both.
///
/// A file the last commit has is restored from it. One it does not have was
/// added since, so there is nothing to restore: it leaves the index and the
/// disk, which is what discarding a new file means everywhere else here. A
/// staged rename names both paths, and each goes the way its own state needs.
async fn discard_staged(repo: &Path, files: &[String]) -> Answer {
    let named: Vec<&str> = files.iter().map(String::as_str).collect();
    // Which of them the last commit has, asked once for the whole list rather
    // than once a file.
    let mut in_head: HashSet<String> = HashSet::new();
    if has_commits(repo).await {
        for batch in in_batches(&named) {
            let mut args = vec!["ls-tree", "-r", "-z", "--name-only", "--full-tree", "HEAD", "--"];
            args.extend_from_slice(batch);
            let listed = spoke_or_refused(run_git(repo, &args).await?)?;
            in_head.extend(
                String::from_utf8_lossy(&listed.stdout)
                    .split('\0')
                    .filter(|path| !path.is_empty())
                    .map(str::to_string),
            );
        }
    }
    let (saved, added): (Vec<&str>, Vec<&str>) =
        named.iter().partition(|file| in_head.contains(**file));

    for batch in in_batches(&saved) {
        let mut args: Vec<&str> =
            vec!["restore", "--staged", "--worktree", "--source=HEAD", "--"];
        args.extend_from_slice(batch);
        spoke_or_refused(run_git(repo, &args).await?)?;
    }
    for batch in in_batches(&added) {
        let mut args: Vec<&str> = vec!["rm", "-f", "-q", "--"];
        args.extend_from_slice(batch);
        spoke_or_refused(run_git(repo, &args).await?)?;
    }
    Ok(did_it())
}

/// Delete files git has never been told about.
///
/// # Endpoint
///
/// `POST /api/git/remove` — `{ path, files }`
///
/// Destructive, and the panel asks first. `git clean` only ever touches
/// untracked files, so a tracked path sent here by mistake is left exactly
/// where it is rather than deleted — the safe way round.
pub async fn remove(GitJson(body): GitJson<FilesRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;

    // No `all` here on purpose. Deleting every untracked file at once is what
    // "Discard all" is for, and it is reached by its own button and its own
    // confirmation.
    if body.files.is_empty() {
        return Err(Refused::new(
            StatusCode::BAD_REQUEST,
            "No files were named".to_string(),
        ));
    }

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    let named: Vec<&str> = body.files.iter().map(String::as_str).collect();
    for batch in in_batches(&named) {
        spoke_or_refused(clean_away(&repo, batch).await?)?;
    }
    Ok(did_it())
}

/// `git clean` over the named paths — never `-x`, so what the project ignores
/// stays on disk.
async fn clean_away(repo: &Path, files: &[&str]) -> Result<Output, Refused> {
    let mut args: Vec<&str> = vec!["clean", "-fdq", "--"];
    args.extend(files.iter().copied());
    run_git(repo, &args).await
}

// ----------------------------------------------------------------------------
// POST /api/git/commit
// ----------------------------------------------------------------------------

/// Request body for saving the picked files.
#[derive(Deserialize)]
pub struct CommitRequest {
    /// Absolute working directory of the repository.
    pub path: String,
    /// The message the user typed.
    pub message: String,
    /// Rewrite the last commit rather than adding one.
    #[serde(default)]
    pub amend: bool,
}

/// Save the picked files under a message.
///
/// Nothing here says who is saving or whether to sign it: `git commit` reads
/// `user.name`, `user.email` and `commit.gpgsign` from the user's own config,
/// which is the identity the rest of their tooling already uses.
///
/// # Endpoint
///
/// `POST /api/git/commit` — `{ path, message, amend? }` → `{ sha }`
pub async fn commit(GitJson(body): GitJson<CommitRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    let mut args = vec!["commit", "-m", body.message.as_str()];
    if body.amend {
        args.push("--amend");
    }
    spoke_or_refused(run_git(&repo, &args).await?)?;

    let head = spoke_or_refused(run_git(&repo, &["rev-parse", "HEAD"]).await?)?;
    let sha = String::from_utf8_lossy(&head.stdout).trim().to_string();
    Ok(Json(serde_json::json!({ "sha": sha })).into_response())
}

// ----------------------------------------------------------------------------
// POST /api/git/undo-commit
// ----------------------------------------------------------------------------

/// Take the last commit back, keeping everything it saved staged.
///
/// `git reset --soft HEAD~1`: the branch moves back one commit and neither the
/// index nor the working tree is touched, so nothing is lost and the same
/// commit can be made again. The very first commit has no parent to move back
/// to, so its ref is removed instead, which leaves the same thing behind: a
/// branch with nothing saved and everything staged.
///
/// The message is handed back so the panel can put it in the box again.
///
/// # Endpoint
///
/// `POST /api/git/undo-commit` — `{ path }` → `{ ok, message }`
pub async fn undo_commit(GitJson(body): GitJson<PathRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    if !has_commits(&repo).await {
        return Err(Refused::new(StatusCode::CONFLICT, "No commits yet."));
    }
    if let Some(under_way) = operation_under_way(&repo).await {
        return Err(Refused::new(
            StatusCode::CONFLICT,
            format!("Finish or abort the {under_way} first."),
        ));
    }
    let said = spoke_or_refused(run_git(&repo, &["log", "-1", "--format=%B"]).await?)?;
    let message = String::from_utf8_lossy(&said.stdout).trim_end().to_string();

    let has_parent = matches!(
        run_git(&repo, &["rev-parse", "--verify", "--quiet", "HEAD~1"]).await,
        Ok(o) if o.status.success()
    );
    if has_parent {
        spoke_or_refused(run_git(&repo, &["reset", "--soft", "HEAD~1"]).await?)?;
    } else {
        spoke_or_refused(run_git(&repo, &["update-ref", "-d", "HEAD"]).await?)?;
    }
    Ok(Json(serde_json::json!({ "ok": true, "message": message })).into_response())
}

// ----------------------------------------------------------------------------
// POST /api/git/fetch, /api/git/pull, /api/git/push
// ----------------------------------------------------------------------------

/// Request body for the routes that need nothing but the repository.
#[derive(Deserialize)]
pub struct PathRequest {
    /// Absolute working directory of the repository.
    pub path: String,
    /// The passphrase for the SSH key, when the user has just been asked for
    /// one. Used for this call and this call only — never stored, never
    /// logged, and gone with the askpass program that read it.
    #[serde(default)]
    pub passphrase: Option<String>,
}

/// What git calls a ref, short — `origin/main` for `@{push}`.
///
/// `None` when there is no such ref at all: a branch following nothing, or a
/// detached HEAD, in which case git exits nonzero and says so on stderr.
async fn named_ref(repo: &Path, which: &str) -> Option<String> {
    let named = run_git(repo, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", which])
        .await
        .ok()?;
    if !named.status.success() {
        return None;
    }
    let named = String::from_utf8_lossy(&named.stdout).trim().to_string();
    if named.is_empty() {
        None
    } else {
        Some(named)
    }
}

/// Where a push from this branch would land, and how far in front of it HEAD
/// is.
///
/// A branch is followed by one ref and pushed to another, and a repository can
/// be set up so those are not the same: `remote.origin.push =
/// refs/heads/ours:refs/heads/main` sends this branch to a name its upstream
/// never hears about. Every count taken against the upstream is then a count
/// of work git has already sent — a panel reading 109 unpushed commits
/// directly after a push that pushed all 109 of them (bw-xp12.1). git alone
/// knows the answer, and calls it `@{push}`.
///
/// `None` when a push goes exactly where the upstream is, which is the
/// ordinary case and the one a count against the upstream already answers, and
/// `None` again when git cannot resolve either ref. In both, the caller's own
/// count stands.
async fn ahead_of_where_a_push_goes(repo: &Path) -> Option<(String, i32)> {
    let sent_to = named_ref(repo, "@{push}").await?;
    if sent_to == named_ref(repo, "@{upstream}").await? {
        return None;
    }
    let counted = run_git(repo, &["rev-list", "--count", &format!("{sent_to}..HEAD")])
        .await
        .ok()?;
    if !counted.status.success() {
        return None;
    }
    let ahead = String::from_utf8_lossy(&counted.stdout).trim().parse().ok()?;
    Some((sent_to, ahead))
}

/// How far the current branch sits from its upstream, or zeroes if it has none.
async fn distance_from_upstream(repo: &Path) -> (i32, i32) {
    let counted = run_git(
        repo,
        &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"],
    )
    .await;
    let Ok(counted) = counted else { return (0, 0) };
    if !counted.status.success() {
        return (0, 0);
    }
    let counts = String::from_utf8_lossy(&counted.stdout);
    let mut counts = counts.split_whitespace();
    let ahead = counts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    let behind = counts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    // Said the same way the status route says it, so a fetch's "12 ahead"
    // and the header's arrow never disagree about the same repository.
    match ahead_of_where_a_push_goes(repo).await {
        Some((_, sent)) => (sent, behind),
        None => (ahead, behind),
    }
}

/// Ask the shared copy what it has, without taking any of it.
///
/// # Endpoint
///
/// `POST /api/git/fetch` — `{ path }` → `{ ahead, behind }`
pub async fn fetch(GitJson(body): GitJson<PathRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    spoke_or_refused(run_git_remote(&repo, &["fetch"], body.passphrase.as_deref()).await?)?;
    let (ahead, behind) = distance_from_upstream(&repo).await;
    Ok(Json(serde_json::json!({ "ahead": ahead, "behind": behind })).into_response())
}

/// Bring in what the shared copy has.
///
/// # Endpoint
///
/// `POST /api/git/pull` — `{ path }` → `{ ok, output }`
pub async fn pull(GitJson(body): GitJson<PathRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    let output =
        spoke_or_refused(run_git_remote(&repo, &["pull"], body.passphrase.as_deref()).await?)?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "output": everything_git_printed(&output),
    }))
    .into_response())
}

/// Request body for sending saved changes back.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PushRequest {
    /// Absolute working directory of the repository.
    pub path: String,
    /// Give this branch a shared copy to follow, on `origin`.
    #[serde(default)]
    pub set_upstream: bool,
    /// The passphrase for the SSH key, when the user has just been asked for
    /// one. Used for this call and this call only — never stored, never
    /// logged, and gone with the askpass program that read it.
    #[serde(default)]
    pub passphrase: Option<String>,
}

/// Send saved changes to the shared copy.
///
/// # Endpoint
///
/// `POST /api/git/push` — `{ path, setUpstream? }` → `{ ok, output }`
pub async fn push(GitJson(body): GitJson<PushRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    // `HEAD` rather than a branch name looked up first: git resolves it to the
    // branch that is checked out and gives the shared copy's branch the same
    // name — what `git push -u origin HEAD` means to anyone who types it.
    let args: Vec<&str> = if body.set_upstream {
        vec!["push", "--set-upstream", "origin", "HEAD"]
    } else {
        vec!["push"]
    };

    let output =
        spoke_or_refused(run_git_remote(&repo, &args, body.passphrase.as_deref()).await?)?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "output": everything_git_printed(&output),
    }))
    .into_response())
}

// ----------------------------------------------------------------------------
// GET /api/git/branches, POST /api/git/checkout
// ----------------------------------------------------------------------------

/// One line of work.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BranchEntry {
    /// Short name, as a person would type it.
    pub name: String,
    /// The shared copy it follows, if it follows one.
    pub upstream: Option<String>,
    /// Commits it has that its upstream does not.
    pub ahead: i32,
    /// Commits its upstream has that it does not.
    pub behind: i32,
    /// Whether this lives on the shared copy rather than here.
    pub is_remote: bool,
}

/// Every line of work a project holds, and which one it is on.
#[derive(Serialize, Debug)]
pub struct BranchesResponse {
    /// The branch that is checked out, or the short commit when detached.
    pub current: String,
    /// Every branch, local ones first as git lists them.
    pub branches: Vec<BranchEntry>,
}

/// `%(HEAD)`, the full ref, the short ref, its upstream and how far it has
/// drifted — tab separated, because a ref name can never contain a tab.
const BRANCH_FORMAT: &str =
    "--format=%(HEAD)%09%(refname)%09%(refname:short)%09%(upstream:short)%09%(upstream:track,nobracket)";

/// Read `%(upstream:track,nobracket)`: `ahead 1, behind 2`, `gone`, or nothing.
fn read_drift(track: &str) -> (i32, i32) {
    let mut ahead = 0;
    let mut behind = 0;
    for piece in track.split(',') {
        let piece = piece.trim();
        if let Some(n) = piece.strip_prefix("ahead ") {
            ahead = n.trim().parse().unwrap_or(0);
        } else if let Some(n) = piece.strip_prefix("behind ") {
            behind = n.trim().parse().unwrap_or(0);
        }
    }
    (ahead, behind)
}

/// List the lines of work a project holds.
///
/// # Endpoint
///
/// `GET /api/git/branches?path=...`
pub async fn branches(GitQuery(params): GitQuery<PathParams>) -> Answer {
    let repo = checked_repo(&params.path)?;

    let listed = read_or_not_a_repository(
        &repo,
        run_git(
            &repo,
            &["for-each-ref", BRANCH_FORMAT, "refs/heads", "refs/remotes"],
        )
        .await?,
    )
    .await?;

    let listed = String::from_utf8_lossy(&listed.stdout);
    let mut current = String::new();
    let mut branches = Vec::new();

    for line in listed.lines() {
        if line.is_empty() {
            continue;
        }
        let mut fields = line.splitn(5, '\t');
        let head = fields.next().unwrap_or("");
        let Some(full) = fields.next() else { continue };
        let Some(name) = fields.next() else { continue };
        let upstream = fields.next().unwrap_or("");
        let track = fields.next().unwrap_or("");

        // `origin/HEAD` points at another branch; it is not a line of work.
        if full.ends_with("/HEAD") {
            continue;
        }
        if head == "*" {
            current = name.to_string();
        }

        let (ahead, behind) = read_drift(track);
        branches.push(BranchEntry {
            name: name.to_string(),
            upstream: if upstream.is_empty() {
                None
            } else {
                Some(upstream.to_string())
            },
            ahead,
            behind,
            is_remote: full.starts_with("refs/remotes/"),
        });
    }

    // Nothing is marked when HEAD is detached, so name the commit instead.
    if current.is_empty() {
        if let Ok(head) = run_git(&repo, &["rev-parse", "--short", "HEAD"]).await {
            if head.status.success() {
                current = String::from_utf8_lossy(&head.stdout).trim().to_string();
            }
        }
    }

    Ok(Json(BranchesResponse { current, branches }).into_response())
}

/// Request body for switching lines of work.
#[derive(Deserialize)]
pub struct CheckoutRequest {
    /// Absolute working directory of the repository.
    pub path: String,
    /// The branch to move to.
    pub branch: String,
    /// Start it here rather than expecting it to exist.
    #[serde(default)]
    pub create: bool,
    /// `branch` names a remote branch: make a local branch that follows it and
    /// move to that, rather than detaching HEAD on the remote's commit.
    #[serde(default)]
    pub track: bool,
}

/// Switch to another line of work.
///
/// # Endpoint
///
/// `POST /api/git/checkout` — `{ path, branch, create? }` → `{ ok }`
pub async fn checkout(GitJson(body): GitJson<CheckoutRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    not_a_switch("branch name", body.branch.as_str())?;
    let args: Vec<&str> = if body.create {
        vec!["checkout", "-b", body.branch.as_str()]
    } else if body.track {
        vec!["checkout", "--track", body.branch.as_str()]
    } else {
        vec!["checkout", body.branch.as_str()]
    };

    spoke_or_refused(run_git(&repo, &args).await?)?;
    Ok(did_it())
}

// ----------------------------------------------------------------------------
// GET /api/git/log
// ----------------------------------------------------------------------------

/// Query parameters for reading recent saved changes.
///
/// Everything past `path` and `limit` is a filter, and every one of them is
/// answered by git itself rather than by sieving what was already read: a
/// search that only looks at the fifty commits the panel happens to have
/// loaded is a search that lies about the history behind them (bw-g6zy.1).
#[derive(Deserialize, Default, Debug)]
pub struct LogParams {
    /// Absolute working directory of the repository.
    pub path: String,
    /// How many to read back.
    #[serde(default = "fifty")]
    pub limit: u32,
    /// How many to step over first, so the panel can walk further back than
    /// one read.
    #[serde(default)]
    pub skip: u32,
    /// Words to look for in the message, case insensitively.
    #[serde(default)]
    pub grep: Option<String>,
    /// Who wrote it, matched the way git matches an author: any part of the
    /// name or the email, case insensitively.
    #[serde(default)]
    pub author: Option<String>,
    /// The earliest date to read, in anything git's own date parser takes —
    /// `2026-01-01` and `2 weeks ago` are both answers.
    #[serde(default)]
    pub since: Option<String>,
    /// The latest date to read, same spelling.
    #[serde(default)]
    pub until: Option<String>,
    /// One commit by name or by any prefix of it. It is looked up beside the
    /// other filters rather than instead of them, so pasting a name finds that
    /// commit even when nothing about it matches the words typed with it.
    #[serde(default)]
    pub sha: Option<String>,
    /// Only commits that touched this path, relative to the repository root.
    #[serde(default)]
    pub file: Option<String>,
    /// The line of work to walk, instead of the one checked out.
    #[serde(default, rename = "ref")]
    pub reference: Option<String>,
    /// Set by a reader who asked for this themselves; see [`StatusParams`].
    #[serde(default)]
    pub fresh: bool,
}

fn fifty() -> u32 {
    50
}

/// One saved change.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CommitEntry {
    /// The full commit name.
    pub sha: String,
    /// The commit name as git abbreviates it.
    pub short_sha: String,
    /// Who wrote it.
    pub author: String,
    /// Their email.
    pub email: String,
    /// When they wrote it, ISO 8601.
    pub date: String,
    /// The first line of the message.
    pub subject: String,
    /// The commits this one was built on, oldest parent first. Two or more of
    /// them means a merge.
    pub parents: Vec<String>,
    /// The branch and tag names standing on this commit, as git decorates
    /// them: `HEAD -> main`, `origin/main`, `tag: v1`.
    pub refs: Vec<String>,
}

/// Recent saved changes.
#[derive(Serialize, Debug)]
pub struct LogResponse {
    /// Newest first.
    pub commits: Vec<CommitEntry>,
}

/// Tab separated for the same reason as the branch format, and NUL separated
/// between commits (`-z`) so a message can hold anything it likes. The subject
/// is last because it is the one field a person can put a tab inside; every
/// field before it is a name, a date or a list git writes itself.
const LOG_FORMAT: &str = "--format=%H%x09%h%x09%an%x09%ae%x09%aI%x09%P%x09%D%x09%s";

/// Split git's decoration list — `HEAD -> main, origin/main, tag: v1` — into
/// the names it names. Empty for a commit nothing points at.
fn read_decorations(field: &str) -> Vec<String> {
    field
        .split(", ")
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

/// Split git's parent list, which is space separated and empty for a first
/// commit.
fn read_parents(field: &str) -> Vec<String> {
    field.split_whitespace().map(str::to_string).collect()
}

/// One record out of `LOG_FORMAT`.
fn read_log_record(record: &str) -> Option<CommitEntry> {
    let mut fields = record.splitn(8, '\t');
    Some(CommitEntry {
        sha: fields.next()?.to_string(),
        short_sha: fields.next()?.to_string(),
        author: fields.next()?.to_string(),
        email: fields.next()?.to_string(),
        date: fields.next()?.to_string(),
        parents: read_parents(fields.next()?),
        refs: read_decorations(fields.next()?),
        subject: fields.next().unwrap_or_default().to_string(),
    })
}

/// A value a person typed, refused if git would read it as a switch.
///
/// Every filter below is handed to git attached to its own option — `--grep=x`
/// rather than `--grep x` — so a value cannot become an option by itself. The
/// two that stand alone are the revision and the pathspec, and this is the
/// guard for them.
fn not_a_switch(what: &str, value: &str) -> Result<(), Refused> {
    if value.starts_with('-') {
        return Err(Refused::new(
            StatusCode::BAD_REQUEST,
            format!("{what} may not begin with a dash: {value}"),
        ));
    }
    Ok(())
}

/// A path a person typed, refused if it climbs out of the repository.
fn inside_the_repo(value: &str) -> Result<(), Refused> {
    let path = Path::new(value);
    if path.is_absolute() || path.components().any(|part| part.as_os_str() == "..") {
        return Err(Refused::new(
            StatusCode::BAD_REQUEST,
            format!("Path must be inside the repository: {value}"),
        ));
    }
    not_a_switch("A path", value)
}

/// Read recent saved changes, filtered the way the panel was asked to.
///
/// # Endpoint
///
/// `GET /api/git/log?path=...&limit=50&skip=0&grep=...&author=...&since=...&until=...&sha=...&file=...&ref=...`
pub async fn log(GitQuery(params): GitQuery<LogParams>) -> Answer {
    let repo = checked_repo(&params.path)?;
    let fresh = params.fresh;
    let question = format!("log {:?}", LogParams { fresh: false, ..clone_of(&params) });
    super::repository_reads::shared(&repo, &question, fresh, || read_log(&repo, params)).await
}

/// A copy of the parameters, used as the cache key for the answer.
fn clone_of(params: &LogParams) -> LogParams {
    LogParams {
        path: params.path.clone(),
        limit: params.limit,
        skip: params.skip,
        grep: params.grep.clone(),
        author: params.author.clone(),
        since: params.since.clone(),
        until: params.until.clone(),
        sha: params.sha.clone(),
        file: params.file.clone(),
        reference: params.reference.clone(),
        fresh: params.fresh,
    }
}

/// Ask git for the history. Every caller goes through the shared reader.
async fn read_log(repo: &Path, params: LogParams) -> Answer {

    let how_many = params.limit.clamp(1, 1000).to_string();
    let mut args: Vec<String> = vec![
        "log".to_string(),
        "-z".to_string(),
        LOG_FORMAT.to_string(),
        "-n".to_string(),
        how_many,
    ];

    if params.skip > 0 {
        args.push(format!("--skip={}", params.skip));
    }
    if let Some(words) = filled(&params.grep) {
        // Fixed strings, not expressions: a person searching for `foo(bar)`
        // means those characters and would be told their own words are a bad
        // regular expression otherwise.
        args.push("--fixed-strings".to_string());
        args.push("--regexp-ignore-case".to_string());
        args.push(format!("--grep={words}"));
    }
    if let Some(who) = filled(&params.author) {
        args.push("--regexp-ignore-case".to_string());
        args.push(format!("--author={who}"));
    }
    if let Some(when) = filled(&params.since) {
        args.push(format!("--since={when}"));
    }
    if let Some(when) = filled(&params.until) {
        args.push(format!("--until={when}"));
    }

    if let Some(line) = filled(&params.reference) {
        not_a_switch("A branch", line)?;
        args.push(line.to_string());
    }
    if let Some(file) = filled(&params.file) {
        inside_the_repo(file)?;
        args.push("--".to_string());
        args.push(file.to_string());
    }

    let spoken: Vec<&str> = args.iter().map(String::as_str).collect();
    let read = run_git(repo, &spoken).await?;

    if !read.status.success() {
        // A project nobody has saved anything in yet has an empty history,
        // which is not a failure worth showing anyone.
        if !has_commits(repo).await {
            return Ok(Json(LogResponse { commits: Vec::new() }).into_response());
        }
        return Err(git_said_no(&read));
    }

    let read = String::from_utf8_lossy(&read.stdout);
    let mut commits: Vec<CommitEntry> = read
        .split('\0')
        .filter(|record| !record.is_empty())
        .filter_map(read_log_record)
        .collect();

    // A name typed into the search box is looked up beside the words, not
    // instead of them: `--grep` never matches a commit's own name, so a person
    // who pastes one and gets an empty list has been told the commit is not
    // there when it is (bw-g6zy.1). A name that resolves to nothing is simply
    // no extra answer, not a failure — half a name is what typing looks like.
    if let Some(named) = filled(&params.sha) {
        if let Some(found) = one_commit(repo, named).await? {
            if !commits.iter().any(|seen| seen.sha == found.sha) {
                commits.insert(0, found);
                commits.truncate(params.limit.clamp(1, 1000) as usize);
            }
        }
    }

    Ok(Json(LogResponse { commits }).into_response())
}

/// The value of an optional parameter, with blank counted as absent: a search
/// box that has been cleared sends an empty string, and `--grep=` matches
/// every commit there is.
fn filled(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// One commit by name or by a prefix of it, or `None` when git does not know
/// that name.
async fn one_commit(repo: &Path, named: &str) -> Result<Option<CommitEntry>, Refused> {
    not_a_switch("A commit ref", named)?;
    let read = run_git(repo, &["log", "-1", "-z", LOG_FORMAT, named, "--"]).await?;
    if !read.status.success() {
        return Ok(None);
    }
    let read = String::from_utf8_lossy(&read.stdout);
    Ok(read
        .split('\0')
        .find(|record| !record.is_empty())
        .and_then(read_log_record))
}

// ----------------------------------------------------------------------------
// GET /api/git/diff
// ----------------------------------------------------------------------------

/// One line of a hunk: what happened to it, and what it says.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    /// `context`, `removed` or `added`.
    pub kind: String,
    /// The line without its leading marker and without its newline.
    pub text: String,
}

/// One run of changed lines with the few unchanged ones around it.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffHunk {
    /// First line of the run on the old side, counting from one.
    pub old_start: u32,
    /// How many lines the run covers on the old side.
    pub old_lines: u32,
    /// First line of the run on the new side, counting from one.
    pub new_start: u32,
    /// How many lines the run covers on the new side.
    pub new_lines: u32,
    /// The run itself, in the order git printed it.
    pub lines: Vec<DiffLine>,
}

/// Everything one file has changed.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffFile {
    /// Path relative to the repository root, as `status` gives it.
    pub path: String,
    /// Where a renamed file came from; `null` for everything else.
    pub old_path: Option<String>,
    /// One of `added`, `modified`, `deleted`, `renamed`, `untracked`,
    /// `typechange`, `conflicted`.
    pub status: String,
    /// Lines this file gained.
    pub additions: u32,
    /// Lines this file lost.
    pub deletions: u32,
    /// A file git will not show as text. It carries no hunks.
    pub binary: bool,
    /// The runs of changed lines, in file order. Empty for a binary file, for
    /// a rename that changed nothing, and for a file left out.
    pub hunks: Vec<DiffHunk>,
    /// Why an untracked file's contents were left out of the diff, which then
    /// lists it with no lines: `large`, a file over [`UNTRACKED_FILE_LIMIT`],
    /// or `many`, a file past the [`UNTRACKED_BUDGET`] the diff reads in all.
    /// Either can be asked for by name (`/api/git/diff?file=`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub omitted: Option<&'static str>,
    /// The size of a file left out as `large`, in bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

/// Every working-tree change against HEAD, one entry per file.
#[derive(Serialize, Debug, Default, PartialEq, Eq)]
pub struct DiffResponse {
    /// Ordered by path, so the same repository always reads the same way.
    pub files: Vec<DiffFile>,
}

/// The empty tree's name, which every git repository has whether or not
/// anything has been saved in it. Diffing against it in a project with no
/// commits yet says the same thing HEAD would if there were one: everything
/// in the index is new.
const THE_EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Take git's `a/` or `b/` prefix off a path out of a patch header, and undo
/// the quoting git puts around a path with an awkward byte in it.
///
/// `/dev/null` stands for "there is no file on this side" and comes back as
/// `None` rather than as a path nothing could open.
fn path_from_header(field: &str) -> Option<String> {
    let field = field.trim_end_matches(['\r']);
    if field == "/dev/null" {
        return None;
    }
    let unquoted = if field.starts_with('"') && field.ends_with('"') && field.len() >= 2 {
        unquote_git_path(&field[1..field.len() - 1])
    } else {
        field.to_string()
    };
    let trimmed = unquoted
        .strip_prefix("a/")
        .or_else(|| unquoted.strip_prefix("b/"))
        .map(str::to_string)
        .unwrap_or(unquoted);
    if trimmed == "/dev/null" || trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Undo the C-style escaping git wraps an awkward path in.
fn unquote_git_path(body: &str) -> String {
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some(other) => out.push(other),
            None => break,
        }
    }
    out
}

/// The two paths out of a `diff --git a/one b/two` line.
///
/// The line has no separator a path could not itself contain, so the split is
/// found by looking for the ` b/` that leaves an `a/` path in front of it. The
/// first one that does is taken, which is right for every path that does not
/// itself hold ` b/`.
fn paths_from_diff_line(line: &str) -> (Option<String>, Option<String>) {
    let Some(rest) = line.strip_prefix("diff --git ") else {
        return (None, None);
    };
    let mut at = 0;
    while let Some(found) = rest[at..].find(" b/") {
        let cut = at + found;
        let left = &rest[..cut];
        let right = &rest[cut + 1..];
        if left.starts_with("a/") || left.starts_with('"') {
            return (path_from_header(left), path_from_header(right));
        }
        at = cut + 1;
    }
    (None, None)
}

/// Read one hunk header, `@@ -oldStart,oldLines +newStart,newLines @@`.
///
/// A count left off means one line, which is git's own shorthand.
fn read_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    let body = line.strip_prefix("@@ ")?;
    let end = body.find(" @@")?;
    let mut sides = body[..end].split(' ');
    let old = sides.next()?.strip_prefix('-')?;
    let new = sides.next()?.strip_prefix('+')?;
    let read = |side: &str| -> Option<(u32, u32)> {
        let mut parts = side.splitn(2, ',');
        let start = parts.next()?.parse().ok()?;
        let count = match parts.next() {
            Some(c) => c.parse().ok()?,
            None => 1,
        };
        Some((start, count))
    };
    let (old_start, old_lines) = read(old)?;
    let (new_start, new_lines) = read(new)?;
    Some((old_start, old_lines, new_start, new_lines))
}

/// Turn one unified patch — however many files it names — into the shape the
/// browser draws.
///
/// Pure on purpose: everything git had to be asked is asked outside, so the
/// awkward halves of the format (a rename that changed nothing and so carries
/// no `---`/`+++` at all, a binary file that carries a sentence instead of a
/// hunk, the `\ No newline at end of file` marker that belongs to the line
/// above it rather than being a line of its own) are pinned by unit tests
/// rather than by a repository somebody has to build first.
pub fn read_unified_patch(patch: &str) -> Vec<DiffFile> {
    let mut files: Vec<DiffFile> = Vec::new();
    let mut in_hunk = false;

    for line in patch.split('\n') {
        if line.starts_with("diff --git ") {
            let (old_side, new_side) = paths_from_diff_line(line);
            files.push(DiffFile {
                // The `diff --git` line names both sides even when the
                // `---`/`+++` pair is missing entirely, which is how a rename
                // that changed nothing and a binary file arrive.
                path: new_side.or(old_side).unwrap_or_default(),
                old_path: None,
                status: "modified".to_string(),
                additions: 0,
                deletions: 0,
                binary: false,
                hunks: Vec::new(),
                omitted: None,
                bytes: None,
            });
            in_hunk = false;
            continue;
        }

        let Some(file) = files.last_mut() else {
            // Anything before the first `diff --git` is not part of a patch.
            continue;
        };

        if !in_hunk {
            if line.starts_with("new file mode") {
                file.status = "added".to_string();
                continue;
            }
            if line.starts_with("deleted file mode") {
                file.status = "deleted".to_string();
                continue;
            }
            if let Some(from) = line.strip_prefix("rename from ") {
                file.status = "renamed".to_string();
                file.old_path = path_from_header(from);
                continue;
            }
            if let Some(to) = line.strip_prefix("rename to ") {
                file.status = "renamed".to_string();
                if let Some(named) = path_from_header(to) {
                    file.path = named;
                }
                continue;
            }
            if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
                file.binary = true;
                continue;
            }
            if line.starts_with("--- ") {
                // The old side is only ever the same name or `/dev/null`
                // here — a rename says where it came from in its own header —
                // so nothing is taken from it.
                continue;
            }
            if let Some(rest) = line.strip_prefix("+++ ") {
                // `/dev/null` on this side is a deletion, and then the name
                // off the `diff --git` line is the one to keep.
                if let Some(named) = path_from_header(rest) {
                    file.path = named;
                }
                continue;
            }
        }

        if let Some((old_start, old_lines, new_start, new_lines)) = read_hunk_header(line) {
            in_hunk = true;
            file.hunks.push(DiffHunk {
                old_start,
                old_lines,
                new_start,
                new_lines,
                lines: Vec::new(),
            });
            continue;
        }

        if !in_hunk {
            continue;
        }

        // `\ No newline at end of file` says something about the line above
        // it, not about a line of its own, and the browser draws lines. It is
        // dropped rather than shown as a line nobody wrote.
        if line.starts_with('\\') {
            continue;
        }

        let (kind, text) = match line.as_bytes().first() {
            Some(b'+') => ("added", &line[1..]),
            Some(b'-') => ("removed", &line[1..]),
            Some(b' ') => ("context", &line[1..]),
            // An unchanged empty line is written as a single space, never as
            // nothing, so a wholly empty line is not part of the hunk — it is
            // the tail left over from splitting the patch on its last newline.
            // Anything else that is not a marker has ended the hunk too.
            _ => {
                in_hunk = false;
                continue;
            }
        };
        match kind {
            "added" => file.additions += 1,
            "removed" => file.deletions += 1,
            _ => {}
        }
        if let Some(hunk) = file.hunks.last_mut() {
            hunk.lines.push(DiffLine {
                kind: kind.to_string(),
                text: text.to_string(),
            });
        }
    }

    files
}

/// The switches every patch here is asked for with: no colour codes to strip,
/// no outside diff program to be surprised by, three lines of context around
/// each run, and renames found rather than reported as a delete and an add.
const PATCH_SWITCHES: &[&str] = &["--no-color", "--no-ext-diff", "--find-renames", "-U3"];

/// Which repository's diff, and optionally which one file of it.
#[derive(Deserialize)]
pub struct DiffParams {
    /// Absolute working directory of the repository.
    pub path: String,
    /// One file, relative to the repository root. Set, the answer is that file
    /// alone and whole, which is how the panel loads a file the full diff
    /// left out.
    #[serde(default)]
    pub file: Option<String>,
}

/// The cache key for a repository's diff (`repository_reads.rs`).
const DIFF: &str = "diff";

/// An untracked file larger than this is listed with its size and not read.
pub const UNTRACKED_FILE_LIMIT: u64 = 1024 * 1024;

/// How much of the untracked files one diff reads in all. Past it, files are
/// listed without their contents.
pub const UNTRACKED_BUDGET: u64 = 4 * 1024 * 1024;

/// How many untracked files one diff reads at most, however small they are.
pub const UNTRACKED_FILES_READ: usize = 1_000;

/// A file asked for by name is read whole up to this size. Past it there is
/// no screen that could show it.
const ONE_FILE_LIMIT: u64 = 64 * 1024 * 1024;

/// Every working-tree change against HEAD.
///
/// # Endpoint
///
/// `GET /api/git/diff?path=...[&file=...]`
///
/// Staged and unstaged together, which is what `git diff HEAD` says and what
/// a person reading "what has this chat changed" means. A file git has never
/// been told about has nothing in HEAD to be compared with, so it comes back
/// as `untracked`, its patch built here from the file itself.
///
/// The cost is a fixed number of git launches however many files there are,
/// and a bounded read of the disk: an untracked file over
/// [`UNTRACKED_FILE_LIMIT`], and every one past [`UNTRACKED_BUDGET`] or
/// [`UNTRACKED_FILES_READ`], is listed with `omitted` set and no lines. A
/// checkout whose `.gitignore` misses its build output has tens of thousands
/// of untracked files, and running git once for each spent the folder's
/// launch budget and failed the whole diff.
///
/// The answer is shared through `repository_reads`, so any number of windows
/// showing one repository cost one read.
pub async fn diff(GitQuery(params): GitQuery<DiffParams>) -> Answer {
    let repo = checked_repo(&params.path)?;
    if let Some(file) = filled(&params.file) {
        inside_the_repo(file)?;
        let files: Vec<DiffFile> = file_patch(&repo, None, file).await.into_iter().collect();
        return Ok(Json(DiffResponse { files }).into_response());
    }
    super::repository_reads::shared(&repo, DIFF, false, || read_diff(&repo)).await
}

/// The diff, read now. Every caller goes through the shared reader.
async fn read_diff(repo: &Path) -> Answer {
    // A project with no commits yet has no HEAD to compare against. The empty
    // tree stands in for it, so everything staged reads as added rather than
    // the whole route dying on `fatal: bad revision 'HEAD'`.
    let base = if has_commits(repo).await {
        "HEAD"
    } else {
        THE_EMPTY_TREE
    };

    let mut args = vec!["diff", base];
    args.extend_from_slice(PATCH_SWITCHES);
    // Outside a repository `git diff` answers with its whole usage text; the
    // mark lets the pane say so in a line instead.
    let patch = read_or_not_a_repository(repo, run_git(repo, &args).await?).await?;
    let mut files = read_unified_patch(&String::from_utf8_lossy(&patch.stdout));

    // Untracked and conflicted files both need `git status` to be found at
    // all: the first is not in the patch above, and the second is in it as an
    // ordinary modification with no sign of the conflict.
    let listed = spoke_or_refused(
        run_git(
            repo,
            &["status", "--porcelain=v2", "-z", "--untracked-files=all"],
        )
        .await?,
    )?;
    let listed = read_porcelain_v2(&listed.stdout);

    if !listed.untracked.is_empty() {
        let top = top_of(repo).await?;
        let mut paths: Vec<String> = listed.untracked.iter().map(|file| file.path.clone()).collect();
        paths.sort();
        let untracked = tokio::task::spawn_blocking(move || untracked_patches(&top, &paths))
            .await
            .map_err(|e| Refused::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        files.extend(untracked);
    }

    for unresolved in &listed.conflicted {
        if let Some(file) = files.iter_mut().find(|f| f.path == unresolved.path) {
            file.status = "conflicted".to_string();
        }
    }

    // A typechange — a file that became a symlink, or the other way about —
    // reads in the patch as an ordinary modification, and only status has the
    // word for it.
    for changed in listed.staged.iter().chain(listed.unstaged.iter()) {
        if changed.status != "typechange" {
            continue;
        }
        if let Some(file) = files.iter_mut().find(|f| f.path == changed.path) {
            if file.status == "modified" {
                file.status = "typechange".to_string();
            }
        }
    }

    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(Json(DiffResponse { files }).into_response())
}

/// The folder at the top of the working tree `repo` is in, which is what the
/// paths `git status` prints are relative to.
async fn top_of(repo: &Path) -> Result<PathBuf, Refused> {
    let top = spoke_or_refused(run_git(repo, &["rev-parse", "--show-toplevel"]).await?)?;
    Ok(PathBuf::from(String::from_utf8_lossy(&top.stdout).trim()))
}

/// The patches of the untracked files `paths`, in that order, within the
/// diff's budget.
///
/// The first files by path are read until [`UNTRACKED_BUDGET`] or
/// [`UNTRACKED_FILES_READ`] is spent, so every read of an unchanged checkout
/// shows the same files. Everything after is listed as `many` without being
/// opened, not even for its size.
fn untracked_patches(top: &Path, paths: &[String]) -> Vec<DiffFile> {
    let mut read: u64 = 0;
    let mut opened: usize = 0;
    let mut spent = false;
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        if !spent {
            match std::fs::symlink_metadata(top.join(path)) {
                // Gone since the status, or a folder (a repository inside
                // this one is listed as its folder): nothing to show.
                Err(_) => continue,
                Ok(meta) if meta.is_dir() => continue,
                Ok(meta) if !meta.file_type().is_symlink() && meta.len() > UNTRACKED_FILE_LIMIT => {
                    files.push(left_out(path, "large", Some(meta.len())));
                    continue;
                }
                Ok(meta) => {
                    if read + meta.len() <= UNTRACKED_BUDGET && opened < UNTRACKED_FILES_READ {
                        read += meta.len();
                        opened += 1;
                        if let Some(file) = untracked_patch(top, path, UNTRACKED_FILE_LIMIT) {
                            files.push(file);
                        }
                        continue;
                    }
                    spent = true;
                }
            }
        }
        files.push(left_out(path, "many", None));
    }
    files
}

/// An untracked file listed without its contents, and why.
fn left_out(path: &str, why: &'static str, bytes: Option<u64>) -> DiffFile {
    DiffFile {
        path: path.to_string(),
        old_path: None,
        status: "untracked".to_string(),
        additions: 0,
        deletions: 0,
        binary: false,
        hunks: Vec::new(),
        omitted: Some(why),
        bytes,
    }
}

/// How many bytes from the start git looks in for a NUL to call a file
/// binary (`buffer_is_binary` in git's `xdiff-interface.c`).
const BINARY_SNIFF: usize = 8000;

/// One untracked file, as the patch `git diff --no-index /dev/null <path>`
/// writes for it: every line added in one hunk, binary when a NUL is in its
/// first [`BINARY_SNIFF`] bytes, a symbolic link as the path it points to.
/// Built here rather than by running git, which costs a launch per file.
///
/// A file over `limit` comes back as `large` with its size. A folder, or a
/// file that vanished since it was listed, is `None`.
fn untracked_patch(top: &Path, path: &str, limit: u64) -> Option<DiffFile> {
    let at = top.join(path);
    let meta = std::fs::symlink_metadata(&at).ok()?;
    let content: Vec<u8> = if meta.file_type().is_symlink() {
        std::fs::read_link(&at).ok()?.into_os_string().into_encoded_bytes()
    } else if meta.is_dir() {
        return None;
    } else if meta.len() > limit {
        return Some(left_out(path, "large", Some(meta.len())));
    } else {
        std::fs::read(&at).ok()?
    };

    let mut file = left_out(path, "", None);
    file.omitted = None;
    if content[..content.len().min(BINARY_SNIFF)].contains(&0) {
        file.binary = true;
        return Some(file);
    }
    if content.is_empty() {
        return Some(file);
    }
    let text = String::from_utf8_lossy(&content);
    let body = text.strip_suffix('\n').unwrap_or(&text);
    let lines: Vec<DiffLine> = body
        .split('\n')
        .map(|line| DiffLine { kind: "added".to_string(), text: line.to_string() })
        .collect();
    let count = u32::try_from(lines.len()).unwrap_or(u32::MAX);
    file.additions = count;
    file.hunks.push(DiffHunk {
        old_start: 0,
        old_lines: 0,
        new_start: 1,
        new_lines: count,
        lines,
    });
    Some(file)
}

/// Every file with an uncommitted change, and the word for what happened to
/// it, for the composer's `@` menu (bw-v79ny.1). Paths are from the repository
/// root, the form a `@diff:` reference names a file in.
pub async fn changed_paths(repo: &Path) -> Vec<(String, String)> {
    let Ok(listed) = run_git(repo, &["status", "--porcelain=v2", "-z", "--untracked-files=all"]).await else {
        return Vec::new();
    };
    if !listed.status.success() {
        return Vec::new();
    }
    let listed = read_porcelain_v2(&listed.stdout);
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |path: &str, status: &str| {
        if !out.iter().any(|(p, _)| p == path) {
            out.push((path.to_string(), status.to_string()));
        }
    };
    for file in &listed.conflicted {
        add(&file.path, "conflicted");
    }
    for file in listed.staged.iter().chain(listed.unstaged.iter()) {
        add(&file.path, &file.status);
    }
    for file in &listed.untracked {
        add(&file.path, "untracked");
    }
    out.sort();
    out
}

/// One file's patch, for a `@diff:` reference handed to an agent
/// (`workbench::references`): the uncommitted change when `commit` is None,
/// what that commit did to it otherwise. `path` is relative to the repository
/// root, the way every diff here names files, whatever folder `repo` is.
/// None when there is no such change, or git cannot say.
pub async fn file_patch(repo: &Path, commit: Option<&str>, path: &str) -> Option<DiffFile> {
    if path.starts_with('-') || commit.is_some_and(|c| c.starts_with('-')) {
        return None;
    }
    let spec = format!(":(top,literal){path}");
    let base = match commit {
        Some(sha) => {
            let parent = format!("{sha}^1");
            if run_git(repo, &["rev-parse", "--verify", "--quiet", &parent]).await.ok()?.status.success() {
                parent
            } else {
                THE_EMPTY_TREE.to_string()
            }
        }
        None if has_commits(repo).await => "HEAD".to_string(),
        None => THE_EMPTY_TREE.to_string(),
    };
    let mut args = vec!["diff", base.as_str()];
    if let Some(sha) = commit {
        args.push(sha);
    }
    args.extend_from_slice(PATCH_SWITCHES);
    args.extend_from_slice(&["--", &spec]);
    let patch = run_git(repo, &args).await.ok()?;
    if !patch.status.success() {
        return None;
    }
    if let Some(file) = read_unified_patch(&String::from_utf8_lossy(&patch.stdout)).into_iter().next() {
        return Some(file);
    }
    if commit.is_some() {
        return None;
    }
    // Not in the patch at all: perhaps a file git has never been told about.
    let others = run_git(repo, &["ls-files", "--others", "--exclude-standard", "--", &spec]).await.ok()?;
    if others.stdout.is_empty() {
        return None;
    }
    let top = top_of(repo).await.ok()?;
    let path = path.to_string();
    tokio::task::spawn_blocking(move || untracked_patch(&top, &path, ONE_FILE_LIMIT)).await.ok().flatten()
}

// ----------------------------------------------------------------------------
// GET /api/git/show
// ----------------------------------------------------------------------------

/// Which commit to open.
#[derive(Deserialize)]
pub struct ShowParams {
    /// Absolute working directory of the repository.
    pub path: String,
    /// The commit's name, or any prefix of it long enough to be unique.
    pub sha: String,
}

/// Everything about one commit that the panel draws above its diff.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CommitDetail {
    /// The full commit name, whatever prefix was asked for.
    pub sha: String,
    /// The commit name as git abbreviates it.
    pub short_sha: String,
    /// Who wrote it.
    pub author: String,
    /// Their email.
    pub email: String,
    /// When they wrote it, ISO 8601.
    pub date: String,
    /// Who committed it, which is the same person as the author until the
    /// change has been rebased, cherry-picked or applied from a patch.
    pub committer: String,
    /// Their email.
    pub committer_email: String,
    /// When they committed it, ISO 8601.
    pub committer_date: String,
    /// The first line of the message.
    pub subject: String,
    /// The whole message, subject line and all, newlines kept.
    pub body: String,
    /// The commits this one was built on, oldest parent first.
    pub parents: Vec<String>,
    /// The branch and tag names standing on this commit.
    pub refs: Vec<String>,
    /// Two parents or more.
    pub merge: bool,
    /// The commit the patch below was taken against: the first parent
    /// ordinarily, and `null` for a first commit, which is compared with
    /// nothing at all.
    pub compared_with: Option<String>,
}

/// One commit, and what it changed.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ShowResponse {
    /// Who wrote it, when, and what they said.
    pub commit: CommitDetail,
    /// Ordered by path, the same shape `/api/git/diff` gives.
    pub files: Vec<DiffFile>,
}

/// The same fields as the log, plus the two committer ones and the whole
/// message. `%B` is last and nothing follows it, because it is the one field
/// that can hold tabs and newlines and anything else a person typed. The
/// subject is not asked for separately: it is the message's first line, and
/// taking it from there cannot come apart from the message it belongs to.
const SHOW_FORMAT: &str =
    "--format=%H%x09%h%x09%an%x09%ae%x09%aI%x09%cn%x09%ce%x09%cI%x09%P%x09%D%x09%B";

/// One commit: who made it, what they said, and the patch it carries.
///
/// # Endpoint
///
/// `GET /api/git/show?path=...&sha=...`
///
/// The patch is taken against the first parent. For an ordinary commit that is
/// the only parent and the plain answer; for a merge it is the change the
/// merge brought in, which is what a person clicking a merge wants to see and
/// what `git show` itself declines to print. A first commit has no parent at
/// all, so it is compared with the empty tree and everything in it reads as
/// added — the same stand-in `/api/git/diff` uses in a project with no
/// history yet.
pub async fn show(GitQuery(params): GitQuery<ShowParams>) -> Answer {
    let repo = checked_repo(&params.path)?;
    let named = params.sha.trim();
    if named.is_empty() {
        return Err(Refused::new(
            StatusCode::BAD_REQUEST,
            "No commit was named".to_string(),
        ));
    }
    not_a_switch("A commit ref", named)?;

    let read = run_git(&repo, &["log", "-1", "-z", SHOW_FORMAT, named, "--"]).await?;
    if !read.status.success() {
        return Err(Refused::new(
            StatusCode::NOT_FOUND,
            format!("Commit {named} not found"),
        ));
    }
    let text = String::from_utf8_lossy(&read.stdout);
    let record = text
        .split('\0')
        .find(|record| !record.is_empty())
        .ok_or_else(|| {
            Refused::new(
                StatusCode::NOT_FOUND,
                format!("Commit {named} not found"),
            )
        })?;

    let commit = read_show_record(record).ok_or_else(|| {
        Refused::new(
            StatusCode::BAD_GATEWAY,
            "Unexpected git output for that commit".to_string(),
        )
    })?;

    let base = commit
        .compared_with
        .clone()
        .unwrap_or_else(|| THE_EMPTY_TREE.to_string());

    let mut args = vec!["diff", &base, &commit.sha];
    args.extend_from_slice(PATCH_SWITCHES);
    let patch = spoke_or_refused(run_git(&repo, &args).await?)?;
    let mut files = read_unified_patch(&String::from_utf8_lossy(&patch.stdout));
    files.sort_by(|left, right| left.path.cmp(&right.path));

    Ok(Json(ShowResponse { commit, files }).into_response())
}

/// One record out of `SHOW_FORMAT`.
fn read_show_record(record: &str) -> Option<CommitDetail> {
    let mut fields = record.splitn(11, '\t');
    let sha = fields.next()?.to_string();
    let short_sha = fields.next()?.to_string();
    let author = fields.next()?.to_string();
    let email = fields.next()?.to_string();
    let date = fields.next()?.to_string();
    let committer = fields.next()?.to_string();
    let committer_email = fields.next()?.to_string();
    let committer_date = fields.next()?.to_string();
    let parents = read_parents(fields.next()?);
    let refs = read_decorations(fields.next()?);
    // `%B` keeps the trailing newline git stores; the message itself ends at
    // the last thing the author wrote.
    let body = fields.next().unwrap_or_default().trim_end().to_string();
    let subject = body.lines().next().unwrap_or_default().to_string();

    Some(CommitDetail {
        merge: parents.len() > 1,
        compared_with: parents.first().cloned(),
        sha,
        short_sha,
        author,
        email,
        date,
        committer,
        committer_email,
        committer_date,
        subject,
        body,
        parents,
        refs,
    })
}

// ----------------------------------------------------------------------------
// GET /api/git/trees, POST /api/git/trees, DELETE /api/git/trees
// ----------------------------------------------------------------------------
//
// A project's checkouts, by name and by nothing else. The older
// `/api/git/worktree*` routes above answer only about a card — they build
// a worktree from a card id where a name belongs — so a person
// choosing where a chat will work could not be served by them at all. These
// take the name the user typed, and the plain word for the thing was already
// spoken for, which is why they are `trees` (bw-ov7a.1).

/// One checkout of a project: the main one, or a worktree standing beside it.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TreeEntry {
    /// The directory's own name, which is what a chat working here is called
    /// after. The main checkout's is the project's own folder name.
    pub name: String,
    /// Where it is on disk, absolute, as git says it.
    pub path: String,
    /// The branch checked out here; absent when the checkout is detached.
    pub branch: Option<String>,
    /// The checkout the repository itself lives in, which cannot be removed.
    pub is_main: bool,
    /// Whether anything here is unsaved — staged, unstaged or untracked.
    pub dirty: bool,
    /// Commits it has that its measure does not, and the other way about.
    ///
    /// Measured against the branch's upstream when it follows one, and
    /// otherwise against the branch the main checkout is on — which is the
    /// question a person asks of a worktree that has never been pushed.
    pub ahead: i32,
    pub behind: i32,
}

/// Every checkout a project has, and where a new one would be put.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TreesResponse {
    /// The main checkout first, as git lists it, then the worktrees.
    pub trees: Vec<TreeEntry>,
    /// The directory a worktree made through this route would go in, so the
    /// person can be told where before they agree to it.
    pub place: String,
}

/// The worktree that has `branch` checked out, if one does.
pub(crate) async fn tree_on_branch(repo: &Path, branch: &str) -> Option<String> {
    let listed = crate::workbench::worktrees::list_output(repo).await.ok()?;
    if !listed.status.success() {
        return None;
    }
    crate::workbench::worktrees::parse_porcelain(&String::from_utf8_lossy(&listed.stdout))
        .into_iter()
        .find(|tree| tree.branch.as_deref() == Some(branch))
        .map(|tree| tree.path.to_string_lossy().into_owned())
}

/// The checkout a directory is inside of, as git sees it from in there.
///
/// A chat works in a folder, and the folder's own name is not the answer: a
/// chat running in `worktrees/bw-1/server/src` is working in the worktree
/// `bw-1`, on `bw-1`'s branch, and that is what the chip on it has to say
/// (bw-ov7a.4). Git answers both from wherever it is asked, so a subdirectory
/// costs nothing extra and a linked worktree names itself rather than the
/// repository it hangs off.
#[derive(Clone, Debug, PartialEq)]
pub struct Checkout {
    /// The checkout's own folder name — the worktree's, not the project's.
    pub folder: String,
    /// The checkout's root.
    pub root: String,
    /// The branch it has out, or nothing when its head is detached.
    pub branch: Option<String>,
}

/// What checkout `at` sits in, or nothing when it is not in a repository.
///
/// One `rev-parse` answers both halves: `--show-toplevel` names the checkout
/// and `--abbrev-ref HEAD` names its branch, printed in the order they are
/// asked for. A detached head says `HEAD`, which is not a branch and is
/// carried as none.
pub async fn checkout_at(at: &Path) -> Option<Checkout> {
    let out = super::git_output(at, &["rev-parse", "--show-toplevel", "--abbrev-ref", "HEAD"])
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let said = String::from_utf8_lossy(&out.stdout);
    let mut lines = said.lines();
    let root = lines.next()?.trim();
    if root.is_empty() {
        return None;
    }
    let head = lines.next().unwrap_or_default().trim();
    Some(Checkout {
        folder: name_of(root),
        root: root.to_string(),
        branch: (!head.is_empty() && head != "HEAD").then(|| head.to_string()),
    })
}

/// The directory's own name — what the chip on a chat says.
fn name_of(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// What this checkout's drift is measured against: its upstream when it
/// follows one, and otherwise the branch the main checkout is on.
async fn measure_for(at: &Path, landing: Option<&str>) -> Option<String> {
    if let Ok(out) =
        super::git_output(at, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}"])
            .await
    {
        if out.status.success() {
            let upstream = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !upstream.is_empty() {
                return Some(upstream);
            }
        }
    }
    landing.map(str::to_string)
}

/// How far this checkout is ahead of and behind what it is measured against.
async fn tree_drift(at: &Path, landing: Option<&str>) -> (i32, i32) {
    let Some(measure) = measure_for(at, landing).await else {
        return (0, 0);
    };
    let range = format!("{measure}...HEAD");
    let Ok(out) = super::git_output(at, &["rev-list", "--left-right", "--count", &range]).await
    else {
        return (0, 0);
    };
    if !out.status.success() {
        return (0, 0);
    }
    // `--left-right --count A...B` prints the left side first: what A has and
    // B does not, which from HEAD's point of view is how far behind it is.
    let said = String::from_utf8_lossy(&out.stdout);
    let mut counts = said.split_whitespace();
    let behind = counts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    let ahead = counts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    (ahead, behind)
}

/// Measure one listed checkout. The main one is measured too, so the user
/// sees the same three numbers for every row.
async fn measure_tree(
    listed: crate::workbench::worktrees::Worktree,
    landing: Option<String>,
) -> TreeEntry {
    let (dirty, (ahead, behind)) = futures::join!(
        crate::workbench::worktrees::dirty(&listed.path),
        tree_drift(&listed.path, landing.as_deref())
    );
    TreeEntry {
        name: name_of(&listed.path),
        path: listed.path.to_string_lossy().into_owned(),
        branch: listed.branch,
        is_main: listed.is_main,
        dirty,
        ahead,
        behind,
    }
}

/// Where a new worktree goes.
///
/// A project that already keeps worktrees somewhere keeps them there — the
/// directory most of its existing ones share, wherever that is, including a
/// place beside the checkout rather than inside it. A project with none gets
/// `worktrees/` under its own root, which is what this product's own trees
/// use. Never guessed from a name the caller sent.
fn place_for_trees(repo: &Path, trees: &[crate::workbench::worktrees::Worktree]) -> PathBuf {
    let mut seen: Vec<(PathBuf, usize)> = Vec::new();
    for beside in trees.iter().filter(|tree| !tree.is_main) {
        let Some(parent) = beside.path.parent() else { continue };
        match seen.iter_mut().find(|(known, _)| known == parent) {
            Some((_, count)) => *count += 1,
            None => seen.push((parent.to_path_buf(), 1)),
        }
    }
    seen.into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(where_they_go, _)| where_they_go)
        .unwrap_or_else(|| repo.join("worktrees"))
}

/// Every checkout of a project.
///
/// # Endpoint
///
/// `GET /api/git/trees?path=...` — `{ trees: [...], place }`
pub async fn trees(GitQuery(params): GitQuery<PathParams>) -> Answer {
    let repo = checked_repo(&params.path)?;
    let listed = read_or_not_a_repository(
        &repo,
        crate::workbench::worktrees::list_output(&repo)
            .await
            .map_err(could_not_run)?,
    )
    .await?;
    let listed = crate::workbench::worktrees::parse_porcelain(&String::from_utf8_lossy(&listed.stdout));
    let place = place_for_trees(&repo, &listed);
    // The main checkout's branch is what a worktree nobody has pushed is
    // measured against, so it is read once and handed to all of them.
    let landing = listed
        .iter()
        .find(|tree| tree.is_main)
        .or_else(|| listed.first())
        .and_then(|main| main.branch.clone());
    let measured = futures::future::join_all(
        listed
            .into_iter()
            .map(|one| measure_tree(one, landing.clone())),
    )
    .await;
    Ok(Json(TreesResponse {
        trees: measured,
        place: place.display().to_string(),
    })
    .into_response())
}

/// Request body for making a checkout.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTreeRequest {
    /// Absolute working directory of the repository.
    pub path: String,
    /// What to call the worktree. A name, not a path: separators in it become
    /// hyphens, and what comes out is both the folder and the name every chat
    /// working there is known by.
    pub name: String,
    /// The branch to check out in it.
    pub branch: String,
    /// Start that branch here rather than expecting it to exist. The same
    /// word `POST /api/git/checkout` uses for the same thing.
    #[serde(default)]
    pub create: bool,
    /// What a new branch starts from. The checkout's current commit when
    /// nothing is named; ignored when the branch already exists.
    #[serde(default)]
    pub base: Option<String>,
}

/// The folder a name the caller chose is made in.
///
/// What arrives here is a name, not a path. Branches are named `feat/login`
/// all day and a worktree's name usually follows its branch, so a separator
/// is part of the name rather than a folder inside a folder: it becomes a
/// hyphen and the worktrees stay side by side in one flat place. `.` and `..`
/// name nothing and fall out, which is also what keeps a name from climbing
/// out of the place worktrees go.
fn folder_name(name: &str) -> Result<String, Refused> {
    let folder = name
        .split(['/', '\\'])
        .map(str::trim)
        .filter(|part| !part.is_empty() && *part != "." && *part != "..")
        .collect::<Vec<_>>()
        .join("-");
    if folder.is_empty() {
        return Err(Refused::new(
            StatusCode::BAD_REQUEST,
            format!("Invalid worktree name: {name:?}"),
        ));
    }
    Ok(folder)
}

/// A worktree's name is one directory name and nothing else: no separator, no
/// climbing out of the place worktrees go, and nothing empty.
fn plain_name(name: &str) -> Result<&str, Refused> {
    let name = name.trim();
    let refuse = || {
        Refused::new(
            StatusCode::BAD_REQUEST,
            format!("Worktree name can't contain path separators: {name:?}"),
        )
    };
    if name.is_empty() || name == "." || name == ".." {
        return Err(refuse());
    }
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(std::path::Component::Normal(_)), None) => Ok(name),
        _ => Err(refuse()),
    }
}

/// Keep the place worktrees go out of the project's own history.
///
/// Only when it is inside the checkout, only when git does not already ignore
/// it, and only ever by adding a line — a worktree's build output showing up
/// as hundreds of thousands of untracked files is what this prevents.
async fn ignore_the_place(repo: &Path, place: &Path) {
    let Ok(inside) = place.strip_prefix(repo) else { return };
    let entry = format!("/{}/", inside.display());
    if let Ok(out) = super::git_output(repo, &["check-ignore", "-q", &place.display().to_string()]).await
    {
        if out.status.success() {
            return;
        }
    }
    let ignores = repo.join(".gitignore");
    let carried = std::fs::read_to_string(&ignores).unwrap_or_default();
    if carried.lines().any(|line| line.trim() == entry.trim()) {
        return;
    }
    let mut writing = carried;
    if !writing.is_empty() && !writing.ends_with('\n') {
        writing.push('\n');
    }
    writing.push_str(&entry);
    writing.push('\n');
    let _ = std::fs::write(&ignores, writing);
}

/// Make a checkout of a project under a name a person chose.
///
/// # Endpoint
///
/// `POST /api/git/trees` — `{ path, name, branch, create?, base? }` → the new
/// [`TreeEntry`]
pub async fn new_tree(GitJson(body): GitJson<NewTreeRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;
    let entry = add_tree(&repo, &body).await?;
    Ok(Json(entry).into_response())
}

/// Make the checkout [`new_tree`] makes, in a repository already checked.
/// Workflow runs call it for each item's branch.
pub(crate) async fn add_tree(repo: &Path, body: &NewTreeRequest) -> Result<TreeEntry, Refused> {
    let repo = repo.to_path_buf();
    let name = folder_name(&body.name)?;
    let name = name.as_str();
    let branch = body.branch.trim();
    if branch.is_empty() {
        return Err(Refused::new(
            StatusCode::BAD_REQUEST,
            "Branch is required",
        ));
    }

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    let listed = read_or_not_a_repository(
        &repo,
        crate::workbench::worktrees::list_output(&repo)
            .await
            .map_err(could_not_run)?,
    )
    .await?;
    let listed = crate::workbench::worktrees::parse_porcelain(&String::from_utf8_lossy(&listed.stdout));
    if let Some(taken) = listed.iter().find(|one| name_of(&one.path) == name) {
        return Err(Refused::new(
            StatusCode::CONFLICT,
            format!("There is already a worktree called {name:?}, at {}", taken.path.display()),
        ));
    }

    let place = place_for_trees(&repo, &listed);
    let where_it_goes = place.join(name);
    if where_it_goes.exists() {
        return Err(Refused::new(
            StatusCode::CONFLICT,
            format!("There is already something at {}", where_it_goes.display()),
        ));
    }
    if let Err(e) = std::fs::create_dir_all(&place) {
        return Err(Refused::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Cannot create {}: {e}", place.display()),
        ));
    }
    ignore_the_place(&repo, &place).await;

    let made = where_it_goes.display().to_string();
    let args: Vec<&str> = if body.create {
        let mut args = vec!["worktree", "add", "-b", branch, made.as_str()];
        if let Some(base) = body.base.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
            args.push(base);
        }
        args
    } else {
        vec!["worktree", "add", made.as_str(), branch]
    };
    // git's own words when it refuses — a branch already checked out in
    // another worktree, a base that is no revision, a branch that exists
    // already — are better than anything invented here.
    spoke_or_refused(run_git(&repo, &args).await?)?;

    let landing = listed
        .iter()
        .find(|tree| tree.is_main)
        .or_else(|| listed.first())
        .and_then(|main| main.branch.clone());
    let entry = measure_tree(
        crate::workbench::worktrees::Worktree {
            path: where_it_goes,
            branch: Some(branch.to_string()),
            is_main: false,
        },
        landing,
    )
    .await;
    Ok(entry)
}

/// Request body for taking a checkout away.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DropTreeRequest {
    /// Absolute working directory of the repository.
    pub path: String,
    /// The worktree's name, as [`trees`] gave it.
    pub name: String,
    /// Take it even though there is unsaved work in it.
    #[serde(default)]
    pub force: bool,
}

/// Take a worktree away.
///
/// The branch it was on is left alone: a person who removes a worktree has
/// said nothing about the work on its branch, and the older card-keyed route
/// above deletes both — and closes the card — which is three decisions taken
/// from one click.
///
/// # Endpoint
///
/// `DELETE /api/git/trees` — `{ path, name, force? }` → `{ ok }`
pub async fn drop_tree(GitJson(body): GitJson<DropTreeRequest>) -> Answer {
    let repo = checked_repo(&body.path)?;
    let name = plain_name(&body.name)?;

    let turn = repo_lock(&repo);
    let _holding = turn.lock().await;

    let listed = read_or_not_a_repository(
        &repo,
        crate::workbench::worktrees::list_output(&repo)
            .await
            .map_err(could_not_run)?,
    )
    .await?;
    let listed = crate::workbench::worktrees::parse_porcelain(&String::from_utf8_lossy(&listed.stdout));
    let Some(going) = listed.iter().find(|one| name_of(&one.path) == name) else {
        return Err(Refused::new(
            StatusCode::NOT_FOUND,
            format!("This project has no worktree called {name:?}"),
        ));
    };
    if going.is_main {
        return Err(Refused::new(
            StatusCode::BAD_REQUEST,
            format!("{name:?} is the project's own checkout, not a worktree of it"),
        ));
    }

    let mut args = vec!["worktree", "remove"];
    if body.force {
        args.push("--force");
    }
    let going_path = going.path.to_string_lossy();
    args.push(going_path.as_ref());
    spoke_or_refused(run_git(&repo, &args).await?)?;
    Ok(did_it())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Somewhere to build a repository that the routes will agree to read.
    ///
    /// The status route turns away anything outside the home directory, so a
    /// test that goes through a route cannot use `/tmp`.
    fn a_scratch_repository_under_home() -> tempfile::TempDir {
        let home = directories::UserDirs::new().unwrap().home_dir().to_path_buf();
        tempfile::Builder::new()
            .prefix(".atelier-git-push-test-")
            .tempdir_in(home)
            .unwrap()
    }

    /// What a route answered, as JSON to be asked about by name.
    async fn read_json(answer: Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX)
            .await
            .expect("a route's whole answer");
        serde_json::from_slice(&bytes).expect("a route answering with JSON")
    }

    fn git(repo: &Path, args: &[&str]) -> String {
        let found = crate::routes::find_git().expect("git on the computer running these tests");
        let output = std::process::Command::new(found)
            .args(args)
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    #[test]
    fn test_branch_status_response_serialization() {
        let response = BranchStatusResponse {
            exists: true,
            ahead: 5,
            behind: 2,
            dirty: false,
        };
        let json = serde_json::to_string(&response).unwrap();
        assert!(json.contains("\"exists\":true"));
        assert!(json.contains("\"ahead\":5"));
        assert!(json.contains("\"behind\":2"));
        assert!(json.contains("\"dirty\":false"));
    }

    /// A repository whose branch is pushed somewhere other than the branch it
    /// follows, which is the whole reason `@{push}` exists.
    ///
    /// Leaves `ours` following `origin/ours` and pushed to `origin/main`, with
    /// three commits that have reached `main` and never reached `ours`. Hands
    /// back the working copy.
    fn a_repository_pushed_somewhere_else(dir: &Path) -> std::path::PathBuf {
        let shared = dir.join("shared.git");
        let repo = dir.join("work");
        std::fs::create_dir_all(&repo).unwrap();
        git(dir, &["init", "-q", "--bare", "-b", "main", shared.to_str().unwrap()]);
        git(&repo, &["init", "-q", "-b", "ours"]);
        git(&repo, &["config", "user.name", "Atelier test"]);
        git(&repo, &["config", "user.email", "atelier@example.invalid"]);
        git(&repo, &["remote", "add", "origin", shared.to_str().unwrap()]);
        std::fs::write(repo.join("kept"), "one\n").unwrap();
        git(&repo, &["add", "kept"]);
        git(&repo, &["commit", "-qm", "first"]);
        // Both names start level, and `ours` is the one the branch follows.
        git(&repo, &["push", "-q", "--set-upstream", "origin", "ours"]);
        git(&repo, &["push", "-q", "origin", "ours:main"]);

        for n in 1..=3 {
            std::fs::write(repo.join("kept"), format!("{n}\n")).unwrap();
            git(&repo, &["commit", "-qam", &format!("work {n}")]);
        }
        // Sent, in full, to a name the upstream never hears about.
        git(&repo, &["config", "remote.origin.push", "refs/heads/ours:refs/heads/main"]);
        git(&repo, &["push", "-q"]);
        repo
    }

    /// The count the panel draws is of work a push would send, not work the
    /// upstream happens not to have. Three commits that reached `main` are not
    /// three commits waiting to go (bw-xp12.1).
    #[tokio::test]
    async fn a_branch_pushed_elsewhere_is_counted_against_where_it_is_pushed() {
        let dir = tempfile::tempdir().unwrap();
        let repo = a_repository_pushed_somewhere_else(dir.path());

        // git itself, asked the ordinary way, still says three.
        assert_eq!(git(&repo, &["rev-list", "--count", "origin/ours..HEAD"]), "3");

        let (sent_to, ahead) = ahead_of_where_a_push_goes(&repo)
            .await
            .expect("a push that goes somewhere other than the upstream");
        assert_eq!(sent_to, "origin/main");
        assert_eq!(ahead, 0);
    }

    /// And the status route says the same, naming the branch it counted
    /// against so the user is not left to guess which `0` this is.
    #[tokio::test]
    async fn status_names_the_branch_a_push_would_go_to() {
        let dir = a_scratch_repository_under_home();
        let repo = a_repository_pushed_somewhere_else(dir.path());

        let answer = status(GitQuery(StatusParams { path: repo.to_string_lossy().into_owned(), fresh: true }))
            .await
            .expect("a status of a repository that exists");
        let said = read_json(answer).await;

        assert_eq!(said["branch"], "ours");
        assert_eq!(said["upstream"], "origin/ours");
        assert_eq!(said["pushTo"], "origin/main");
        assert_eq!(said["ahead"], 0);
        assert_eq!(said["behind"], 0);
    }

    /// The ordinary repository — pushed where it is followed — is untouched by
    /// any of this, and says nothing extra.
    #[tokio::test]
    async fn a_branch_pushed_where_it_is_followed_says_nothing_extra() {
        let dir = a_scratch_repository_under_home();
        let repo = a_repository_pushed_somewhere_else(dir.path());
        // Take the odd refspec back off and the two refs agree again.
        git(&repo, &["config", "--unset", "remote.origin.push"]);

        assert!(ahead_of_where_a_push_goes(&repo).await.is_none());

        let answer = status(GitQuery(StatusParams { path: repo.to_string_lossy().into_owned(), fresh: true }))
            .await
            .expect("a status of a repository that exists");
        let said = read_json(answer).await;

        assert_eq!(said["pushTo"], serde_json::Value::Null);
        assert_eq!(said["ahead"], 3);
    }

    #[tokio::test]
    async fn branch_exists_distinguishes_lines_of_work_from_other_revisions() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        git(repo, &["init", "-q"]);
        git(repo, &["config", "user.name", "Atelier test"]);
        git(repo, &["config", "user.email", "atelier@example.invalid"]);
        // A user who signs tags would turn this plain tag into one that asks for a message.
        git(repo, &["config", "tag.gpgsign", "false"]);
        std::fs::write(repo.join("kept"), "one\n").unwrap();
        git(repo, &["add", "kept"]);
        git(repo, &["commit", "-qm", "first"]);
        git(repo, &["branch", "real-work"]);
        git(repo, &["tag", "release-name"]);
        let revision = git(repo, &["rev-parse", "HEAD"]);

        assert!(check_branch_exists(repo, "real-work").await);
        assert!(!check_branch_exists(repo, "release-name").await);
        assert!(!check_branch_exists(repo, &revision).await);
    }

    /// With nothing carried, the remote call still goes through ssh — the
    /// plain one — and it is the added switch that keeps it from asking.
    #[test]
    fn a_setup_that_carries_no_ssh_command_gets_a_plain_one_that_cannot_ask() {
        assert_eq!(with_batch_mode(None, None), "ssh -o BatchMode=yes");
    }

    /// A user who has told git which key to use, or which ssh to run, keeps
    /// it. Disabling the asking must not disable their setup with it.
    #[test]
    fn an_ssh_command_the_setup_carries_is_kept_underneath_the_switch() {
        assert_eq!(
            with_batch_mode(None, Some("ssh -i /keys/deploy".to_string())),
            "ssh -i /keys/deploy -o BatchMode=yes"
        );
        assert_eq!(
            with_batch_mode(Some("ssh -F /etc/ssh_conf".to_string()), None),
            "ssh -F /etc/ssh_conf -o BatchMode=yes"
        );
    }

    /// git reads `GIT_SSH_COMMAND` ahead of `core.sshCommand`, and so does
    /// this: were it the other way round, a remote call would run an ssh git
    /// itself would not have run.
    #[test]
    fn the_environment_is_read_ahead_of_the_repositorys_own_config() {
        assert_eq!(
            with_batch_mode(
                Some("ssh -i /keys/from-env".to_string()),
                Some("ssh -i /keys/from-config".to_string()),
            ),
            "ssh -i /keys/from-env -o BatchMode=yes"
        );
    }

    /// An empty variable is not a command. Left in front, it would put a bare
    /// `-o BatchMode=yes` where the program name belongs.
    #[test]
    fn an_empty_ssh_command_is_not_mistaken_for_one() {
        assert_eq!(
            with_batch_mode(Some("   ".to_string()), Some("ssh -i /keys/real".to_string())),
            "ssh -i /keys/real -o BatchMode=yes"
        );
        assert_eq!(with_batch_mode(Some(String::new()), None), "ssh -o BatchMode=yes");
    }

    /// What a refusal put on the wire, so a test can read the answer the panel
    /// will read rather than the struct behind it.
    async fn answered(refused: Refused) -> (StatusCode, serde_json::Value) {
        let response = refused.into_response();
        let code = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        (code, serde_json::from_slice(&bytes).unwrap())
    }

    /// The one refusal a passphrase could clear, in every wording ssh gives
    /// it. The parenthesis is left open on purpose: ssh lists the methods it
    /// tried, so the tail differs from setup to setup.
    #[test]
    fn a_key_refusal_is_recognised_however_ssh_lists_its_methods() {
        assert!(a_key_could_fix_it(
            "git@github.com: Permission denied (publickey)."
        ));
        assert!(a_key_could_fix_it(
            "git@example.com: Permission denied (publickey,gssapi-keyex,gssapi-with-mic)."
        ));
        assert!(a_key_could_fix_it(
            "Load key \"/home/someone/.ssh/id_ed25519\": incorrect passphrase supplied to decrypt private key"
        ));
    }

    /// Everything else keeps the refusal it had. Offering to unlock a key for
    /// a rejected push or an HTTPS password would send the user looking for
    /// a passphrase that was never the trouble.
    #[test]
    fn the_offer_is_not_made_for_refusals_a_key_cannot_clear() {
        assert!(!a_key_could_fix_it(
            "remote: Support for password authentication was removed.\nfatal: Authentication failed for 'https://github.com/o/r.git/'"
        ));
        assert!(!a_key_could_fix_it(
            " ! [rejected]        main -> main (non-fast-forward)"
        ));
        assert!(!a_key_could_fix_it("CONFLICT (content): Merge conflict in kept"));
        assert!(!a_key_could_fix_it("nothing to commit, working tree clean"));
    }

    /// The answer the panel reads: its own status, the flag, and git's words
    /// still leading.
    #[tokio::test]
    async fn a_key_refusal_is_answered_apart_from_every_other_one() {
        let denied = "git@github.com: Permission denied (publickey).";
        let output = std::process::Output {
            status: failed_status(),
            stdout: Vec::new(),
            stderr: denied.as_bytes().to_vec(),
        };

        let (code, body) = answered(git_said_no(&output)).await;
        assert_eq!(code, StatusCode::UNAUTHORIZED);
        assert_eq!(body["needsPassphrase"], serde_json::json!(true));
        assert_eq!(body["error"], serde_json::json!(denied));
    }

    /// An ordinary refusal is untouched: the status it always had, and no flag
    /// at all rather than a `false` a reader could take for a considered no.
    #[tokio::test]
    async fn an_ordinary_refusal_carries_no_offer_of_a_passphrase() {
        let output = std::process::Output {
            status: failed_status(),
            stdout: Vec::new(),
            stderr: b" ! [rejected] main -> main (fetch first)".to_vec(),
        };

        let (code, body) = answered(git_said_no(&output)).await;
        assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(body.get("needsPassphrase").is_none());
    }

    /// A nonzero exit to build the two refusals above out of.
    fn failed_status() -> std::process::ExitStatus {
        let found = crate::routes::find_git().expect("git on the computer running these tests");
        std::process::Command::new(found)
            .args(["rev-parse", "--verify", "definitely-not-a-revision"])
            .current_dir(std::env::temp_dir())
            .output()
            .unwrap()
            .status
    }

    /// The askpass program carries no secret of its own: it reads the one name the
    /// server puts the passphrase under. Were the two to drift apart, ssh
    /// would be handed an empty line and the unlock would fail for no visible
    /// reason.
    #[test]
    fn the_askpass_program_reads_the_name_the_passphrase_is_sent_under() {
        assert!(ASKPASS_HELPER.contains(PASSPHRASE_VARIABLE));
    }

    /// What ssh gets when it runs the askpass program: the passphrase, and only the
    /// passphrase. Run as a program, the way ssh runs it, with the prompt it
    /// would have shown passed along as ssh passes it.
    #[cfg(unix)]
    #[test]
    fn the_askpass_program_hands_ssh_the_passphrase_it_was_given() {
        let askpass = askpass_for_one_call().unwrap();

        let said = std::process::Command::new(&askpass.program)
            .arg("Enter passphrase for key '/home/someone/.ssh/id_ed25519': ")
            .env(PASSPHRASE_VARIABLE, "open sesame")
            .output()
            .unwrap();

        assert!(said.status.success());
        assert_eq!(String::from_utf8_lossy(&said.stdout), "open sesame\n");
    }

    /// The passphrase is never written down. The program on disk is the same
    /// bytes whatever the secret is, and it is readable by nobody but its
    /// owner — as is the directory it sits in, so no one else can put a
    /// different program there for ssh to run instead.
    #[cfg(unix)]
    #[test]
    fn nothing_of_the_passphrase_is_left_on_disk_and_nobody_else_may_look() {
        use std::os::unix::fs::PermissionsExt;

        let askpass = askpass_for_one_call().unwrap();
        let written = std::fs::read_to_string(&askpass.program).unwrap();
        assert_eq!(written, ASKPASS_HELPER);
        assert!(!written.contains("open sesame"));

        let mode = |at: &Path| std::fs::metadata(at).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&askpass.program), 0o700);
        assert_eq!(mode(askpass.program.parent().unwrap()), 0o700);
    }

    /// Releasing the askpass program takes it off disk, which is what makes it last
    /// exactly one call.
    #[cfg(unix)]
    #[test]
    fn the_askpass_program_goes_away_when_it_is_let_go() {
        let askpass = askpass_for_one_call().unwrap();
        let was_at = askpass.program.clone();
        assert!(was_at.exists());

        drop(askpass);
        assert!(!was_at.exists());
    }

    /// The whole chain, through git and the ssh git runs: a passphrase handed
    /// to the route reaches ssh, and the askpass program it came through has been removed by the
    /// time the call answers — even though this call fails, which is the way
    /// round that would leave it behind if it were only removed on success.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_passphrase_reaches_ssh_and_the_askpass_program_is_gone_afterwards() {
        use std::os::unix::fs::PermissionsExt;

        if std::env::var("GIT_SSH_COMMAND").is_ok_and(|carried| !carried.trim().is_empty()) {
            eprintln!("skipped: GIT_SSH_COMMAND is set, so this test cannot choose the ssh");
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        git(repo, &["init", "-q"]);

        // Stands in for ssh meeting a locked key: it asks the way ssh asks —
        // by running whatever `SSH_ASKPASS` names — writes down both the
        // answer and where it had to go for it, then refuses like ssh does.
        let told = repo.join("what-ssh-was-told");
        let fake_ssh = repo.join("ssh-that-asks");
        std::fs::write(
            &fake_ssh,
            format!(
                "#!/bin/sh\n\
                 echo \"$SSH_ASKPASS\" > {told}\n\
                 \"$SSH_ASKPASS\" 'Enter passphrase: ' >> {told}\n\
                 echo 'git@example.invalid: Permission denied (publickey).' >&2\n\
                 exit 255\n",
                told = told.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&fake_ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        git(repo, &["config", "core.sshCommand", fake_ssh.to_str().unwrap()]);
        git(repo, &["remote", "add", "origin", "git@example.invalid:some/repo.git"]);

        let answered = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            run_git_remote(repo, &["fetch", "origin"], Some("open sesame")),
        )
        .await
        .expect("the call answered rather than waiting on a prompt")
        .expect("git ran");
        assert!(!answered.status.success());

        let told = std::fs::read_to_string(&told).expect("ssh was asked to authenticate");
        let (askpass_was_at, given) = told.split_once('\n').unwrap();
        assert_eq!(
            given.trim(),
            "open sesame",
            "ssh should be handed the passphrase the request carried"
        );
        assert!(
            !Path::new(askpass_was_at).exists(),
            "the askpass program should be gone once the call is over, and this one failed"
        );
    }

    /// The two ways of running ssh are exclusive, and this is why: `BatchMode`
    /// disables the asking altogether, the askpass program included, so a call that
    /// means to answer a passphrase must not carry it. The no-passphrase call
    /// sets it; the passphrase call leaves the ssh command alone.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_call_carrying_a_passphrase_does_not_also_forbid_the_asking() {
        if std::env::var("GIT_SSH_COMMAND").is_ok_and(|carried| !carried.trim().is_empty()) {
            eprintln!("skipped: GIT_SSH_COMMAND is set, so this test cannot choose the ssh");
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        git(repo, &["init", "-q"]);
        git(repo, &["config", "core.sshCommand", "ssh -i /keys/theirs"]);

        // What the no-passphrase call runs.
        assert_eq!(
            ssh_that_cannot_ask(repo).await,
            "ssh -i /keys/theirs -o BatchMode=yes"
        );
    }

    /// The point of the switch: a remote call against a copy whose ssh cannot
    /// let anyone in comes back and says so, rather than sitting on a
    /// passphrase prompt that no one in front of the app can answer.
    ///
    /// The fake ssh here is the test's stand-in for a locked key: it is what
    /// `ssh` would be if it could never authenticate. Were the switch missing,
    /// a real locked key would stop at a prompt on the server's own terminal
    /// and this call would never return; the deadline is what fails the test.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_remote_call_that_cannot_get_in_answers_instead_of_waiting() {
        use std::os::unix::fs::PermissionsExt;

        // The test picks its ssh through `core.sshCommand`, which a
        // `GIT_SSH_COMMAND` in the environment running the tests would beat —
        // correctly, and the precedence tests above cover that. There is then
        // no way to say which ssh git runs, so there is nothing here to prove.
        if std::env::var("GIT_SSH_COMMAND").is_ok_and(|carried| !carried.trim().is_empty()) {
            eprintln!("skipped: GIT_SSH_COMMAND is set, so this test cannot choose the ssh");
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        git(repo, &["init", "-q"]);

        // Refuses exactly as ssh does when no key it can offer is accepted.
        let fake_ssh = repo.join("ssh-that-never-gets-in");
        std::fs::write(
            &fake_ssh,
            "#!/bin/sh\necho 'git@example.invalid: Permission denied (publickey).' >&2\nexit 255\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake_ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        git(repo, &["config", "core.sshCommand", fake_ssh.to_str().unwrap()]);
        git(repo, &["remote", "add", "origin", "git@example.invalid:some/repo.git"]);

        let answered = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            run_git_remote(repo, &["fetch", "origin"], None),
        )
        .await
        .expect("the call answered rather than waiting on a prompt")
        .expect("git ran");

        assert!(!answered.status.success());
        assert!(
            String::from_utf8_lossy(&answered.stderr).contains("Permission denied (publickey)"),
            "the user should get ssh's own words back: {}",
            String::from_utf8_lossy(&answered.stderr)
        );
    }

    /// A chat's worktree deleted from under it is a folder that has been removed, not
    /// an error to print: the panel is told so by a flag, the way it is told
    /// about a folder that is no repository, and offers to bring it back.
    #[tokio::test]
    async fn a_folder_that_was_deleted_is_marked_as_missing() {
        let dir = a_scratch_repository_under_home();
        let gone = dir.path().join("a-worktree-that-was-deleted");

        let refused = checked_repo(&gone.to_string_lossy()).expect_err("a folder that is not there");
        let (_, said) = answered(refused).await;

        assert_eq!(said["folderMissing"], true, "no folderMissing flag in {said}");
        assert!(said.get("notARepository").is_none(), "a missing folder was called no repository: {said}");
    }

    #[tokio::test]
    async fn bare_repository_worktrees_place_siblings_beside_them_and_allow_removing_first_linked() {
        let dir = a_scratch_repository_under_home();
        let seed = dir.path().join("seed");
        let bare = dir.path().join("repo.git");
        let main_wt = dir.path().join("main");
        std::fs::create_dir_all(&seed).unwrap();
        git(&seed, &["init", "-q", "-b", "main"]);
        git(&seed, &["config", "user.name", "Atelier test"]);
        git(&seed, &["config", "user.email", "atelier@example.invalid"]);
        git(&seed, &["config", "commit.gpgsign", "false"]);
        std::fs::write(seed.join("readme.txt"), "hello\n").unwrap();
        git(&seed, &["add", "readme.txt"]);
        git(&seed, &["commit", "-qm", "initial"]);

        git(dir.path(), &["clone", "-q", "--bare", seed.to_str().unwrap(), bare.to_str().unwrap()]);
        git(&bare, &["worktree", "add", "-q", main_wt.to_str().unwrap(), "main"]);

        // Listing from the linked worktree of a bare repo must not mark it isMain,
        // and must place new worktrees beside it (in dir.path()), not inside main_wt/worktrees.
        let answer = trees(GitQuery(PathParams { path: main_wt.to_string_lossy().into_owned() }))
            .await
            .expect("listing worktrees of a bare repo");
        let listed = read_json(answer).await;
        assert_eq!(listed["trees"].as_array().unwrap().len(), 1);
        assert_eq!(listed["trees"][0]["name"], "main");
        assert_eq!(listed["trees"][0]["isMain"], false);
        assert_eq!(
            std::fs::canonicalize(listed["place"].as_str().unwrap()).unwrap(),
            std::fs::canonicalize(dir.path()).unwrap()
        );

        // Create a second linked worktree beside `main`, then remove the first linked
        // worktree (`main`) via `drop_tree` using the second worktree as repo path.
        let feat = add_tree(
            &main_wt,
            &NewTreeRequest {
                path: main_wt.to_string_lossy().into_owned(),
                name: "feat".to_string(),
                branch: "feat".to_string(),
                create: true,
                base: None,
            },
        )
        .await
        .expect("creating second linked worktree");
        let feat_path = PathBuf::from(&feat.path);
        assert_eq!(
            std::fs::canonicalize(feat_path.parent().unwrap()).unwrap(),
            std::fs::canonicalize(dir.path()).unwrap()
        );

        let dropped = drop_tree(GitJson(DropTreeRequest {
            path: feat.path.clone(),
            name: "main".to_string(),
            force: false,
        }))
        .await
        .expect("removing the first linked worktree of a bare repo must succeed");
        assert_eq!(dropped.status(), StatusCode::OK);
        assert!(!main_wt.exists());
    }
}

#[cfg(test)]
mod porcelain_tests {
    use super::*;

    /// The exact framing `git status --porcelain=v2 -z` produces: NUL after
    /// every record, and a second NUL-separated record after a rename containing
    /// the path the file came from.
    const SAMPLE: &str = concat!(
        "# branch.oid 4e4cffc8ac33e870bf9f869f0b3a7e840091fcb3\0",
        "# branch.head main\0",
        "# branch.upstream origin/main\0",
        "# branch.ab +3 -4\0",
        "1 A. N... 000000 100644 100644 0000000000000000000000000000000000000000 3e75765 added.txt\0",
        "1 MM N... 100644 100644 100644 5626abf 5626abf spaced name.txt\0",
        "1 .D N... 100644 100644 000000 5626abf 5626abf gone.txt\0",
        "1 .T N... 100644 100644 120000 5626abf 5626abf now a link\0",
        "2 RM N... 100644 100644 100644 dcc2780 dcc2780 R100 new name.txt\0",
        "old name.txt\0",
        "u UU N... 100644 100644 100644 100644 aaa bbb ccc fought over.txt\0",
        "? loose file.txt\0",
        "! ignored.txt\0",
    );

    #[test]
    fn the_branch_header_is_read() {
        let status = read_porcelain_v2(SAMPLE.as_bytes());
        assert_eq!(status.branch, "main");
        assert_eq!(status.upstream.as_deref(), Some("origin/main"));
        assert_eq!(status.ahead, 3);
        assert_eq!(status.behind, 4);
        assert!(!status.detached);
    }

    #[test]
    fn a_rename_keeps_the_path_it_came_from_and_is_not_read_as_an_entry() {
        let status = read_porcelain_v2(SAMPLE.as_bytes());

        let renamed = status
            .staged
            .iter()
            .find(|f| f.path == "new name.txt")
            .expect("the renamed file is staged");
        assert_eq!(renamed.status, "renamed");
        assert_eq!(renamed.orig_path.as_deref(), Some("old name.txt"));

        // The second half of the rename record is a path, not an entry: it
        // must not turn up anywhere as a file of its own.
        assert!(!status.staged.iter().any(|f| f.path == "old name.txt"));
        assert!(!status.unstaged.iter().any(|f| f.path == "old name.txt"));
        assert!(!status.untracked.iter().any(|f| f.path == "old name.txt"));
    }

    #[test]
    fn each_letter_lands_on_the_side_it_belongs_to() {
        let status = read_porcelain_v2(SAMPLE.as_bytes());

        let staged: Vec<_> = status
            .staged
            .iter()
            .map(|f| (f.path.as_str(), f.status.as_str()))
            .collect();
        assert!(staged.contains(&("added.txt", "added")));
        assert!(staged.contains(&("spaced name.txt", "modified")));
        assert!(staged.contains(&("new name.txt", "renamed")));

        let unstaged: Vec<_> = status
            .unstaged
            .iter()
            .map(|f| (f.path.as_str(), f.status.as_str()))
            .collect();
        assert!(unstaged.contains(&("spaced name.txt", "modified")));
        assert!(unstaged.contains(&("gone.txt", "deleted")));
        assert!(unstaged.contains(&("now a link", "typechange")));
        // A rename lives in the index; the working-tree change on top of it
        // carries no original path.
        let also_modified = status
            .unstaged
            .iter()
            .find(|f| f.path == "new name.txt")
            .expect("the renamed file was modified afterwards");
        assert_eq!(also_modified.orig_path, None);

        // `A.` and `.D` each belong to one side only.
        assert!(!status.unstaged.iter().any(|f| f.path == "added.txt"));
        assert!(!status.staged.iter().any(|f| f.path == "gone.txt"));
    }

    #[test]
    fn unmerged_untracked_and_ignored_are_told_apart() {
        let status = read_porcelain_v2(SAMPLE.as_bytes());
        assert_eq!(
            status.conflicted,
            vec![NamedPath { path: "fought over.txt".to_string() }]
        );
        assert_eq!(
            status.untracked,
            vec![NamedPath { path: "loose file.txt".to_string() }]
        );
        // An unmerged file is not also a change on either side.
        assert!(!status.staged.iter().any(|f| f.path == "fought over.txt"));
        assert!(!status.unstaged.iter().any(|f| f.path == "fought over.txt"));
        // `!` records are ignored files and are never reported.
        assert!(!status.untracked.iter().any(|f| f.path == "ignored.txt"));
    }

    #[test]
    fn a_detached_head_is_named_by_its_commit() {
        let raw = concat!(
            "# branch.oid 4e4cffc8ac33e870bf9f869f0b3a7e840091fcb3\0",
            "# branch.head (detached)\0",
        );
        let status = read_porcelain_v2(raw.as_bytes());
        assert!(status.detached);
        assert_eq!(status.branch, "4e4cffc");
    }

    #[test]
    fn nothing_at_all_parses_to_nothing_at_all() {
        let status = read_porcelain_v2(b"");
        assert!(status.staged.is_empty());
        assert!(status.unstaged.is_empty());
        assert!(status.untracked.is_empty());
        assert!(status.conflicted.is_empty());
    }

    #[test]
    fn drift_is_read_off_the_track_field() {
        assert_eq!(read_drift("ahead 1, behind 2"), (1, 2));
        assert_eq!(read_drift("ahead 7"), (7, 0));
        assert_eq!(read_drift("behind 9"), (0, 9));
        assert_eq!(read_drift("gone"), (0, 0));
        assert_eq!(read_drift(""), (0, 0));
    }
}

/// Reading git's unified patch, which is the format the diff route answers out
/// of (bw-rx1y.2). Kept apart from the status format above because the awkward
/// parts are different ones: headers that stand in for a missing hunk, and a
/// marker that is not a line.
#[cfg(test)]
mod patch_tests {
    use super::*;


    /// The plain case: one file, one run of changed lines.
    #[test]
    fn one_hunk_carries_its_counts_and_its_lines() {
        let patch = "\
diff --git a/src/one.txt b/src/one.txt
index 1234567..89abcde 100644
--- a/src/one.txt
+++ b/src/one.txt
@@ -1,4 +1,4 @@
 first
-second
+SECOND
 third
 fourth
";
        let files = read_unified_patch(patch);
        assert_eq!(files.len(), 1);
        let file = &files[0];
        assert_eq!(file.path, "src/one.txt");
        assert_eq!(file.old_path, None);
        assert_eq!(file.status, "modified");
        assert_eq!(file.additions, 1);
        assert_eq!(file.deletions, 1);
        assert!(!file.binary);
        assert_eq!(file.hunks.len(), 1);
        let hunk = &file.hunks[0];
        assert_eq!(
            (hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines),
            (1, 4, 1, 4)
        );
        assert_eq!(
            hunk.lines,
            vec![
                DiffLine { kind: "context".into(), text: "first".into() },
                DiffLine { kind: "removed".into(), text: "second".into() },
                DiffLine { kind: "added".into(), text: "SECOND".into() },
                DiffLine { kind: "context".into(), text: "third".into() },
                DiffLine { kind: "context".into(), text: "fourth".into() },
            ]
        );
    }

    /// Two runs far enough apart that git left the middle out: each keeps its
    /// own place in the file, which is the only way the panel can draw the gap
    /// between them.
    #[test]
    fn several_hunks_each_keep_their_own_place_in_the_file() {
        let patch = "\
diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1,3 +1,3 @@
 one
-two
+TWO
@@ -20,3 +20,4 @@ fn something()
 twenty
+added here
 twenty-one
";
        let files = read_unified_patch(patch);
        assert_eq!(files.len(), 1);
        let hunks = &files[0].hunks;
        assert_eq!(hunks.len(), 2);
        assert_eq!((hunks[0].old_start, hunks[0].new_start), (1, 1));
        assert_eq!(
            (hunks[1].old_start, hunks[1].old_lines, hunks[1].new_start, hunks[1].new_lines),
            (20, 3, 20, 4)
        );
        assert_eq!(files[0].additions, 2);
        assert_eq!(files[0].deletions, 1);
    }

    /// A new file: nothing on the old side, and a header that says so.
    #[test]
    fn a_pure_add_says_added_and_starts_the_old_side_at_zero() {
        let patch = "\
diff --git a/new.txt b/new.txt
new file mode 100644
index 0000000..422c2b7
--- /dev/null
+++ b/new.txt
@@ -0,0 +1,2 @@
+a
+b
";
        let files = read_unified_patch(patch);
        assert_eq!(files[0].path, "new.txt");
        assert_eq!(files[0].status, "added");
        assert_eq!(files[0].additions, 2);
        assert_eq!(files[0].deletions, 0);
        assert_eq!(files[0].hunks[0].old_start, 0);
        assert_eq!(files[0].hunks[0].old_lines, 0);
    }

    /// A file that has been removed. `+++ /dev/null` names nothing, so the name has to
    /// come off the `diff --git` line above it.
    #[test]
    fn a_pure_delete_is_still_named_though_the_new_side_is_nothing() {
        let patch = "\
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
index 422c2b7..0000000
--- a/gone.txt
+++ /dev/null
@@ -1,2 +0,0 @@
-a
-b
";
        let files = read_unified_patch(patch);
        assert_eq!(files[0].path, "gone.txt");
        assert_eq!(files[0].status, "deleted");
        assert_eq!(files[0].additions, 0);
        assert_eq!(files[0].deletions, 2);
    }

    /// A rename that changed nothing at all carries no `---`/`+++` pair and no
    /// hunk — only the two `rename` headers. Both ends have to be read off
    /// them or the file arrives nameless.
    #[test]
    fn a_rename_that_changed_nothing_still_names_both_ends() {
        let patch = "\
diff --git a/old/name.txt b/new/name.txt
similarity index 100%
rename from old/name.txt
rename to new/name.txt
";
        let files = read_unified_patch(patch);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "new/name.txt");
        assert_eq!(files[0].old_path.as_deref(), Some("old/name.txt"));
        assert_eq!(files[0].status, "renamed");
        assert!(files[0].hunks.is_empty());
        assert_eq!((files[0].additions, files[0].deletions), (0, 0));
    }

    /// A rename that also changed something keeps its hunks.
    #[test]
    fn a_rename_that_changed_something_keeps_its_hunks() {
        let patch = "\
diff --git a/old.txt b/new.txt
similarity index 60%
rename from old.txt
rename to new.txt
index 1234567..89abcde 100644
--- a/old.txt
+++ b/new.txt
@@ -1,2 +1,2 @@
 kept
-was
+is
";
        let files = read_unified_patch(patch);
        assert_eq!(files[0].path, "new.txt");
        assert_eq!(files[0].old_path.as_deref(), Some("old.txt"));
        assert_eq!(files[0].status, "renamed");
        assert_eq!(files[0].hunks.len(), 1);
    }

    /// git says a sentence instead of a patch for a file it will not show as
    /// text. There is nothing to draw, and the panel has to be told why.
    #[test]
    fn a_binary_file_is_flagged_and_carries_no_hunks() {
        let patch = "\
diff --git a/logo.png b/logo.png
index 1234567..89abcde 100644
Binary files a/logo.png and b/logo.png differ
";
        let files = read_unified_patch(patch);
        assert_eq!(files[0].path, "logo.png");
        assert!(files[0].binary);
        assert!(files[0].hunks.is_empty());
        assert_eq!((files[0].additions, files[0].deletions), (0, 0));
    }

    /// `\ No newline at end of file` belongs to the line above it. Drawn as a
    /// line of its own it would read as content nobody wrote, so it is dropped
    /// and it counts towards nothing.
    #[test]
    fn the_no_newline_marker_is_dropped_rather_than_drawn() {
        let patch = "\
diff --git a/tail.txt b/tail.txt
--- a/tail.txt
+++ b/tail.txt
@@ -1,2 +1,2 @@
 kept
-was
\\ No newline at end of file
+is
\\ No newline at end of file
";
        let files = read_unified_patch(patch);
        let lines = &files[0].hunks[0].lines;
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|line| !line.text.starts_with("No newline")));
        assert_eq!((files[0].additions, files[0].deletions), (1, 1));
    }

    /// One patch naming several files splits into one entry each, and a file
    /// after a binary one still reads.
    #[test]
    fn one_patch_naming_several_files_splits_into_one_entry_each() {
        let patch = "\
diff --git a/one.png b/one.png
Binary files a/one.png and b/one.png differ
diff --git a/two.txt b/two.txt
--- a/two.txt
+++ b/two.txt
@@ -1 +1 @@
-was
+is
";
        let files = read_unified_patch(patch);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "one.png");
        assert!(files[0].binary);
        assert_eq!(files[1].path, "two.txt");
        assert_eq!(files[1].hunks[0].lines.len(), 2);
        // A count left off a hunk header means one line, which is git's own
        // shorthand and not a zero.
        assert_eq!(files[1].hunks[0].old_lines, 1);
        assert_eq!(files[1].hunks[0].new_lines, 1);
    }

    /// A path with a space in it is ordinary, and the `diff --git` line has no
    /// separator a path could not itself contain.
    #[test]
    fn a_path_with_a_space_in_it_is_read_off_the_header() {
        let patch = "\
diff --git a/my notes/a b.txt b/my notes/a b.txt
Binary files a/my notes/a b.txt and b/my notes/a b.txt differ
";
        let files = read_unified_patch(patch);
        assert_eq!(files[0].path, "my notes/a b.txt");
    }
}

/// The routes on a checkout with thousands of files in it.
#[cfg(test)]
mod at_scale_tests;
