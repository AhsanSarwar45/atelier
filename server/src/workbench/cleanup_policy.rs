//! Conditions shared by workflow completion, Storage previews and scheduled cleanup.
use super::{
    cleanup::{Effect, Rule, Target},
    registry::WorkbenchRegistry,
    status,
    store::Session,
    worktrees,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Conditions {
    pub workflow_id: Option<String>,
    pub workflow_states: Option<Vec<String>>,
    pub task_states: Option<Vec<String>>,
    pub chat_states: Option<Vec<String>>,
    pub git_states: Option<Vec<String>>,
    pub include_shared: bool,
    pub include_reused: bool,
    pub include_retained: bool,
    pub include_unpushed: bool,
}

const FINISHED: &[&str] = &["done", "none"];
const CLOSED: &[&str] = &["done", "cancelled", "none"];
const IDLE: &[&str] = &["idle", "none"];
const CLEAN: &[&str] = &["clean"];

fn allows(selected: &Option<Vec<String>>, defaults: &[&str], state: &str) -> bool {
    selected
        .as_ref()
        .map_or_else(|| defaults.contains(&state), |list| list.iter().any(|s| s == state))
}

#[derive(Debug, Default)]
pub struct Activity {
    workflows: Vec<(String, String)>,
    tasks: Vec<String>,
    chats: HashSet<&'static str>,
}

impl Conditions {
    pub fn validate(&self) -> Result<(), String> {
        for (values, valid) in [
            (
                &self.workflow_states,
                &["none", "queued", "running", "waiting", "needs_owner", "stopped", "done"][..],
            ),
            (
                &self.task_states,
                &[
                    "none",
                    "pending",
                    "todo",
                    "in_progress",
                    "blocked",
                    "review",
                    "done",
                    "cancelled",
                ][..],
            ),
            (&self.chat_states, &["none", "idle", "active", "queued"][..]),
            (&self.git_states, &["clean", "dirty"][..]),
        ] {
            if let Some(invalid) = values.iter().flatten().find(|s| !valid.contains(&s.as_str())) {
                return Err(format!("Unknown cleanup condition: {invalid}"));
            }
        }
        Ok(())
    }

    // A restriction must match every linked record. One finished run cannot
    // make the worktree of another, unfinished run eligible.
    pub fn exclusion(&self, activity: &Activity, tree: bool) -> Option<String> {
        if let Some(id) = self.workflow_id.as_deref().filter(|id| !id.is_empty()) {
            if activity.workflows.is_empty() || activity.workflows.iter().any(|(workflow, _)| workflow != id) {
                return Some("Outside the selected workflow".into());
            }
        }
        if tree || self.workflow_states.is_some() {
            if activity.workflows.is_empty() && !allows(&self.workflow_states, FINISHED, "none") {
                return Some("No linked workflow".into());
            }
            for (_, state) in &activity.workflows {
                if !allows(&self.workflow_states, FINISHED, state) {
                    return Some(match state.as_str() {
                        "needs_owner" => "Workflow needs input".into(),
                        _ => format!("Workflow is {state}"),
                    });
                }
            }
        }
        if tree || self.task_states.is_some() {
            if activity.tasks.is_empty() && !allows(&self.task_states, CLOSED, "none") {
                return Some("No linked task".into());
            }
            for state in &activity.tasks {
                if !allows(&self.task_states, CLOSED, state) {
                    return Some(format!("Task is {}", state.replace('_', " ")));
                }
            }
        }
        if tree || self.chat_states.is_some() {
            if activity.chats.is_empty() && !allows(&self.chat_states, IDLE, "none") {
                return Some("No linked chat".into());
            }
            for state in ["active", "queued", "idle"] {
                if activity.chats.contains(state) && !allows(&self.chat_states, IDLE, state) {
                    return Some(match state {
                        "queued" => "Chat has queued messages".into(),
                        _ => format!("Chat is {state}"),
                    });
                }
            }
        }
        None
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Checkout {
    pub path: PathBuf,
    branch: Option<String>,
    key: String,
    reused: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub path: PathBuf,
    pub action: String,
    pub reason: String,
}

impl Decision {
    pub fn keep(path: &Path, reason: impl Into<String>) -> Self {
        Self {
            path: path.to_owned(),
            action: "keep".into(),
            reason: reason.into(),
        }
    }

    pub fn failed(path: &Path, reason: String) -> Self {
        Self {
            path: path.to_owned(),
            action: "failed".into(),
            reason,
        }
    }
}

// Git can reuse the private directory name, branch and path. A file in
// that directory survives commits and restarts but not worktree removal.
async fn checkout_key(home: &Path, tree: &Path, register: bool) -> Result<String, String> {
    let private = worktrees::git(tree, &["rev-parse", "--absolute-git-dir"]).await?;
    let dir = Path::new(private.trim_end());
    let common = std::fs::read_to_string(dir.join("commondir")).map_err(|e| e.to_string())?;
    let main_dir = if home.join(".git").is_dir() {
        home.join(".git")
    } else {
        PathBuf::from(
            worktrees::git(home, &["rev-parse", "--absolute-git-dir"])
                .await?
                .trim_end(),
        )
    };
    if worktrees::canonical(&dir.join(common.trim_end())) != worktrees::canonical(&main_dir) {
        return Err("Worktree belongs to a different repository".into());
    }
    if !register && dir.join("locked").try_exists().map_err(|e| e.to_string())? {
        return Err("Git worktree is locked".into());
    }
    let link = std::fs::read_to_string(dir.join("gitdir")).map_err(|e| e.to_string())?;
    if !tree.join(".git").is_file() || worktrees::canonical(&dir.join(link.trim_end())) != tree.join(".git") {
        return Err("Cannot verify linked checkout".into());
    }
    let marker = dir.join("atelier-checkout-id");
    if register {
        use std::io::Write;
        match std::fs::File::create_new(&marker) {
            Ok(mut file) => file
                .write_all(uuid::Uuid::new_v4().to_string().as_bytes())
                .map_err(|e| e.to_string())?,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.to_string()),
        }
    }
    match std::fs::read_to_string(marker) {
        Ok(value) => uuid::Uuid::parse_str(&value)
            .map(|v| v.to_string())
            .map_err(|e| e.to_string()),
        // Previews must never write to worktrees outside a workflow.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let created = std::fs::metadata(dir)
                .and_then(|m| m.created())
                .map_err(|e| e.to_string())?;
            Ok(format!("{private}:{created:?}"))
        }
        Err(e) => Err(e.to_string()),
    }
}

impl Checkout {
    pub async fn register(project: &Path, cwd: &Path, reused: bool) -> Result<Option<Self>, String> {
        let path = worktrees::canonical(cwd);
        let trees = worktrees::list(project).await?;
        let Some(home) = trees.iter().find(|t| t.is_main) else {
            return Ok(None);
        };
        let Some(tree) = trees
            .iter()
            .find(|t| !t.is_main && worktrees::canonical(&t.path) == path)
        else {
            return Ok(None);
        };
        Ok(Some(Self {
            key: checkout_key(&home.path, &path, true).await?,
            path,
            branch: tree.branch.clone(),
            reused,
        }))
    }
}

struct Link {
    session: Option<String>,
    workflow: String,
    status: String,
    cwd: Option<PathBuf>,
    checkout: Option<Checkout>,
    retained: bool,
}

#[derive(Default)]
pub struct Snapshot {
    sessions: Vec<Session>,
    active: HashSet<String>,
    queued: HashSet<String>,
    tasks: HashMap<String, Vec<String>>,
    runs: Vec<Link>,
}

impl Snapshot {
    pub async fn read(registry: &WorkbenchRegistry) -> Result<Self, String> {
        registry
            .database()
            .read_tasks(|store| {
                let db = store.connection();
                let sessions = store.list_sessions(None)?;
                let active = store.active_session_ids()?.into_iter().collect();
                let queued = db
                    .prepare("SELECT DISTINCT session_id FROM queued_message")?
                    .query_map([], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                let mut tasks: HashMap<String, Vec<String>> = HashMap::new();
                let mut query = db.prepare(
                    "SELECT session_id, status FROM task WHERE session_id IS NOT NULL
                UNION ALL SELECT session_id, status FROM task_proposal WHERE status='pending'",
                )?;
                let mut rows = query.query([])?;
                while let Some(row) = rows.next()? {
                    tasks.entry(row.get(0)?).or_default().push(row.get(1)?);
                }
                let runs = db
                    .prepare("SELECT session_id, workflow_id, status, cwd, checkout, retained FROM workflow_run")?
                    .query_map([], |row| {
                        Ok(Link {
                            session: row.get(0)?,
                            workflow: row.get(1)?,
                            status: row.get(2)?,
                            cwd: row.get::<_, Option<String>>(3)?.map(PathBuf::from),
                            checkout: row
                                .get::<_, Option<String>>(4)?
                                .and_then(|json| serde_json::from_str(&json).ok()),
                            retained: row.get(5)?,
                        })
                    })?
                    .collect::<rusqlite::Result<_>>()?;
                Ok(Self {
                    sessions,
                    active,
                    queued,
                    tasks,
                    runs,
                })
            })
            .await
    }

    fn add_chat(&self, facts: &mut Activity, id: &str) {
        if let Some(tasks) = self.tasks.get(id) {
            facts.tasks.extend(tasks.iter().cloned());
        }
        if self.active.contains(id) {
            facts.chats.insert("active");
        }
        if self.queued.contains(id) {
            facts.chats.insert("queued");
        }
        if !self.queued.contains(id) && !self.active.contains(id) {
            facts.chats.insert("idle");
        }
    }

    pub fn chat(&self, id: &str) -> Activity {
        let mut activity = Activity::default();
        self.add_chat(&mut activity, id);
        for run in self.runs.iter().filter(|r| r.session.as_deref() == Some(id)) {
            activity.workflows.push((run.workflow.clone(), run.status.clone()));
        }
        activity
    }

    pub fn projects(&self) -> impl Iterator<Item = (&str, &str)> {
        self.sessions
            .iter()
            .map(|s| (s.project_id.as_str(), s.project_path.as_str()))
    }
}

/// Both triggers re-read the checkout and the chat registry inside this lock.
static REMOVAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Clone)]
struct Candidate {
    home: PathBuf,
    checkout: Checkout,
    before: Option<DateTime<Utc>>,
}

struct Inspection<'a> {
    chats: Vec<&'a Session>,
    decision: Decision,
    dirty: bool,
}

impl Candidate {
    fn registered(&self, trees: &[worktrees::Worktree]) -> Result<(), String> {
        let path = &self.checkout.path;
        if !trees
            .iter()
            .any(|t| !t.is_main && t.path == *path && t.branch == self.checkout.branch)
            || path == &self.home
            || worktrees::canonical(path) != *path
        {
            return Err("The checkout changed since it was selected".into());
        }
        if trees
            .iter()
            .any(|tree| tree.path != *path && tree.path.starts_with(path))
        {
            return Err("Contains another worktree".into());
        }
        Ok(())
    }

    async fn verify(&self) -> Result<(), String> {
        self.registered(&worktrees::list(&self.home).await?)?;
        if checkout_key(&self.home, &self.checkout.path, false).await? != self.checkout.key {
            return Err("The checkout changed since it was selected".into());
        }
        Ok(())
    }

    async fn inspect<'a>(&self, data: &'a Snapshot, conditions: &Conditions) -> Result<Inspection<'a>, String> {
        let path = &self.checkout.path;
        let mut facts = Activity::default();
        let mut last = None;
        let mut chats = Vec::new();
        for chat in &data.sessions {
            if !worktrees::canonical(Path::new(&chat.cwd)).starts_with(path) {
                continue;
            }
            chats.push(chat);
            data.add_chat(&mut facts, &chat.id);
            for at in std::iter::once(&chat.last_active_at).chain(chat.last_spoke_at.iter()) {
                let stamp = DateTime::parse_from_rfc3339(at)
                    .map_err(|e| e.to_string())?
                    .with_timezone(&Utc);
                last = last.max(Some(stamp));
            }
        }
        let mut reused = self.checkout.reused;
        let mut retained = false;
        for run in &data.runs {
            let linked_chat = chats.iter().any(|c| run.session.as_ref() == Some(&c.id));
            let linked_cwd = run.cwd.as_ref().is_some_and(|cwd| cwd.starts_with(path));
            if !linked_cwd && !linked_chat {
                continue;
            }
            if let Some(old) = &run.checkout {
                if old.path == *path && old.key != self.checkout.key {
                    // A previous run at this path has no authority over a replacement.
                    if linked_chat {
                        return Ok(Inspection {
                            chats,
                            dirty: false,
                            decision: Decision::keep(path, "An earlier chat refers to a different checkout"),
                        });
                    }
                    continue;
                }
                reused |= old.path == *path && old.reused;
            }
            retained |= run.retained;
            facts.workflows.push((run.workflow.clone(), run.status.clone()));
            if let Some(id) = &run.session {
                if !linked_chat {
                    data.add_chat(&mut facts, id);
                }
            }
        }
        let mut result = Inspection {
            chats,
            dirty: false,
            decision: Decision::keep(path, "No matching cleanup rule"),
        };
        let exclude = if retained && !conditions.include_retained {
            Some("Workflow keeps this worktree".into())
        } else if reused && !conditions.include_reused {
            Some("Workflow reused an existing worktree".into())
        } else if (result.chats.len() > 1 || facts.workflows.len() > 1) && !conditions.include_shared {
            Some("Shared worktree".into())
        } else {
            conditions.exclusion(&facts, true)
        };
        if let Some(reason) = exclude {
            result.decision.reason = reason;
            return Ok(result);
        }
        if result
            .chats
            .iter()
            .any(|chat| status::is_active(&chat.state) || data.active.contains(&chat.id))
        {
            result.decision.reason = "A chat is still working".into();
            return Ok(result);
        }
        if let Some(cutoff) = self.before {
            let activity = match last {
                Some(at) => at,
                None => std::fs::metadata(path)
                    .and_then(|m| m.modified())
                    .map_err(|e| e.to_string())?
                    .into(),
            };
            if activity >= cutoff {
                result.decision.reason = "Recent activity".into();
                return Ok(result);
            }
        }
        let dirty = !worktrees::git(
            path,
            &[
                "--no-optional-locks",
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=normal",
                "--ignore-submodules=none",
            ],
        )
        .await?
        .is_empty();
        result.dirty = dirty;
        if !allows(&conditions.git_states, CLEAN, if dirty { "dirty" } else { "clean" }) {
            result.decision.reason = if dirty { "Uncommitted changes" } else { "Clean worktree" }.into();
            return Ok(result);
        }
        if !conditions.include_unpushed {
            // In a local repository there are no tracking refs. The main checkout
            // still protects commits reachable from its HEAD.
            let refs = worktrees::git(
                path,
                &["for-each-ref", "--count=1", "--format=%(refname)", "refs/remotes/"],
            )
            .await?;
            let base = if refs.is_empty() {
                worktrees::git(&self.home, &["rev-parse", "HEAD"]).await?
            } else {
                "--remotes".into()
            };
            if !worktrees::git(path, &["rev-list", "-1", "HEAD", "--not", base.trim()])
                .await?
                .is_empty()
            {
                result.decision.reason = "Unpushed commits".into();
                return Ok(result);
            }
        }
        if self.checkout.branch.is_none()
            && !worktrees::git(
                path,
                &["rev-list", "-1", "HEAD", "--not", "--branches", "--tags", "--remotes"],
            )
            .await?
            .is_empty()
        {
            result.decision.reason = "No branch or tag preserves this detached commit".into();
            return Ok(result);
        }
        result.decision.action = "delete".into();
        result.decision.reason = if dirty {
            "Includes uncommitted changes"
        } else if self.before.is_some() {
            "Matches cleanup rule"
        } else {
            "Workflow completed"
        }
        .into();
        Ok(result)
    }

    async fn apply(&self, registry: &WorkbenchRegistry, conditions: &Conditions) -> Decision {
        let _guard = REMOVAL.lock().await;
        let path = &self.checkout.path;
        if let Err(e) = self.verify().await {
            return Decision::keep(path, e);
        }
        let data = match Snapshot::read(registry).await {
            Err(e) => return Decision::failed(path, e),
            Ok(data) => data,
        };
        let check = match self.inspect(&data, conditions).await {
            Err(e) => return Decision::failed(path, e),
            Ok(check) => check,
        };
        if check.decision.action != "delete" {
            return check.decision;
        }
        let mut moved = Vec::new();
        let removal = async {
            for chat in check.chats {
                moved.push(chat);
                registry.move_chat(chat, &self.home).await?;
            }
            // Retiring a provider may take time. Do not remove a new checkout
            // or one that acquired a chat during that interval.
            let mut updated = Snapshot::read(registry).await?;
            if updated
                .sessions
                .iter()
                .any(|s| worktrees::canonical(Path::new(&s.cwd)).starts_with(path))
            {
                return Err("A chat joined this worktree".into());
            }
            // Compare with the same linked chats, excluding just our own move
            // from their activity dates. Tasks, queues and runs may have changed.
            for chat in &moved {
                let Some(current) = updated.sessions.iter_mut().find(|s| s.id == chat.id) else {
                    return Err("A linked chat was removed".into());
                };
                if Path::new(&current.cwd) != self.home || current.last_spoke_at != chat.last_spoke_at {
                    return Err("A linked chat changed".into());
                }
                current.cwd.clone_from(&chat.cwd);
                current.last_active_at.clone_from(&chat.last_active_at);
            }
            let final_check = self.inspect(&updated, conditions).await?;
            if final_check.decision.action != "delete" {
                return Err(final_check.decision.reason);
            }
            self.verify().await?;
            worktrees::remove(&self.home, path, final_check.dirty).await
        }
        .await;
        if let Err(mut reason) = removal {
            for chat in moved {
                if let Ok(Some(current)) = registry.database().get_session(chat.id.clone()).await {
                    if Path::new(&current.cwd) == self.home {
                        if let Err(error) = registry.move_chat(&current, Path::new(&chat.cwd)).await {
                            reason.push_str(&format!(". Could not restore chat location: {error}"));
                        }
                    }
                }
            }
            return Decision::failed(path, reason);
        }
        check.decision
    }
}

pub async fn finish(
    registry: &WorkbenchRegistry,
    project: &Path,
    checkout: &Checkout,
    conditions: &Conditions,
) -> Decision {
    let home = match worktrees::list(project).await {
        Ok(trees) => trees.into_iter().find(|t| t.is_main).map(|t| t.path),
        Err(e) => return Decision::failed(&checkout.path, e),
    };
    let Some(home) = home else {
        return Decision::keep(&checkout.path, "No main checkout");
    };
    Candidate {
        home,
        checkout: checkout.clone(),
        before: None,
    }
    .apply(registry, conditions)
    .await
}

/// Worktree cleanup is a separate action: a rule that takes a chat never
/// authorizes removal of its checkout. Evaluate overlapping rules against the
/// same snapshot, then recheck the chosen action at execution time.
pub async fn storage(
    registry: &WorkbenchRegistry,
    settings: &crate::db::Database,
    snapshot: &Snapshot,
    rules: &[Rule],
    effects: &mut [Effect],
    execute: bool,
    now: DateTime<Utc>,
) -> Result<Vec<Decision>, String> {
    let enabled: Vec<_> = rules
        .iter()
        .enumerate()
        .filter(|(_, r)| r.enabled && r.delete == Target::Worktrees)
        .collect();
    if enabled.is_empty() {
        return Ok(Vec::new());
    }
    let mut projects: BTreeMap<String, PathBuf> = snapshot
        .projects()
        .filter(|(id, _)| enabled.iter().any(|(_, rule)| rule.project_id.as_deref() == Some(*id)))
        .map(|(id, path)| (id.into(), PathBuf::from(path)))
        .collect();
    for p in settings.get_projects_filtered(false, true).map_err(|e| e.to_string())? {
        projects.insert(p.id, PathBuf::from(p.local_path.unwrap_or(p.path)));
    }
    let mut claimed = HashSet::new();
    let mut outcomes = BTreeMap::new();
    let mut selected = Vec::new();
    let defaults = Conditions::default();
    for (id, project) in projects {
        let applicable: Vec<_> = enabled
            .iter()
            .copied()
            .filter(|(_, r)| r.project_id.as_ref().is_none_or(|p| p == &id))
            .collect();
        if applicable.is_empty() || !project.join(".git").exists() {
            continue;
        }
        let trees = worktrees::list(&project).await?;
        let Some(home) = trees.iter().find(|t| t.is_main).map(|t| &t.path) else {
            continue;
        };
        if worktrees::canonical(&project) != *home {
            continue;
        }
        for tree in trees.iter().filter(|t| !t.is_main && t.path.is_dir()) {
            let path = &tree.path;
            let identity = checkout_key(home, path, false).await;
            for &(index, rule) in &applicable {
                let conditions = rule.conditions.as_ref().unwrap_or(&defaults);
                let candidate = Candidate {
                    home: home.clone(),
                    before: Some(now - chrono::Duration::days(rule.days() as i64)),
                    checkout: Checkout {
                        path: path.clone(),
                        branch: tree.branch.clone(),
                        reused: false,
                        key: identity.clone().unwrap_or_default(),
                    },
                };
                let decision = if claimed.contains(path) {
                    Decision::keep(path, "Already matched another rule")
                } else if let Err(error) = &identity {
                    Decision::keep(path, error.clone())
                } else if let Err(reason) = candidate.registered(&trees) {
                    Decision::keep(path, reason)
                } else {
                    candidate.inspect(snapshot, conditions).await?.decision
                };
                if decision.action == "delete" {
                    claimed.insert(path.clone());
                    selected.push((candidate, conditions));
                }
                if execute {
                    outcomes.entry(path.clone()).or_insert_with(|| decision.clone());
                }
                effects[index].worktrees.push(decision);
            }
        }
    }
    if execute {
        for (candidate, conditions) in selected {
            let decision = candidate.apply(registry, conditions).await;
            outcomes.insert(decision.path.clone(), decision);
        }
    }
    Ok(outcomes.into_values().collect())
}
