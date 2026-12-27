//! Clearing old chats and worktrees according to Storage rules.
//!
//! A rule specifies an age, an action and optional project and activity
//! filters. Worktree deletion has its own action and Git conditions. Rules are
//! kept in the settings table as one list (`storage.cleanup.rules`); none are
//! set by default, and with none set nothing is ever removed.
//!
//! The same plan answers the screen's preview and the run itself, so what a
//! rule says it will do is what it does. Whole chats go through the same
//! delete a person's own delete takes, provider record included. An archived
//! chat leaves the record for a compressed file of its own and can be put
//! back; a rule that deletes chats deletes archives of that age too. Images
//! and files are marked removed in the storage index and their stored file is
//! deleted once no chat still shows it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::cleanup_policy::{self, Conditions, Decision, Snapshot};
use super::protocol::{Command, CommandKind};
use super::registry::WorkbenchRegistry;
use super::storage_index::{AssetReferences, Indexed, Kind, StorageIndex};
use super::store::{self as chat_store, ArchivedChat};

pub const RULES: &str = "storage.cleanup.rules";
pub const LAST_RUN: &str = "storage.cleanup.last-run";

/// The most rules a list may hold. More than this is not a policy any person
/// can read at a glance.
const MOST_RULES: usize = 20;

/// The oldest age a rule may name: ten years.
const LONGEST_DAYS: u32 = 3650;

/// Chats deleted or archived in one run. Each delete asks its provider to
/// delete its own record, which starts the provider once; the rest wait for
/// the next run.
const CHATS_PER_RUN: usize = 200;

/// How often the scheduler looks, and how long a run counts for.
const LOOK_EVERY: Duration = Duration::from_secs(3600);
const RUN_EVERY: chrono::Duration = chrono::Duration::hours(23);

/// A stored file no chat shows is only called unused once it is this old, so
/// an image on its way into a chat is never taken.
const UNUSED_AFTER: Duration = Duration::from_secs(7 * 24 * 3600);

/// How recently the installed copy must have said what it shows before any
/// other copy deletes a file from the store they share.
const OWNER_FRESH: Duration = Duration::from_secs(2 * 3600);

/// Pages handed back to the disk per writer turn, so appends wait no longer
/// than one short step (16 MB at the default page size).
const RECLAIM_STEP: i64 = 4096;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Unit {
    Days,
    Weeks,
    Months,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Chats,
    Archive,
    Images,
    Files,
    Output,
    Worktrees,
}

impl Target {
    fn kind(self) -> Option<Kind> {
        match self {
            Target::Images => Some(Kind::Images),
            Target::Files => Some(Kind::Files),
            _ => None,
        }
    }

    /// Whether the rule takes the whole chat out of the record.
    fn removes(self) -> bool {
        matches!(self, Target::Chats | Target::Archive)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub enabled: bool,
    pub amount: u32,
    pub unit: Unit,
    pub delete: Target,
    /// One project, or every project when absent.
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conditions: Option<Conditions>,
}

impl Rule {
    pub fn days(&self) -> u32 {
        self.amount.saturating_mul(match self.unit {
            Unit::Days => 1,
            Unit::Weeks => 7,
            Unit::Months => 30,
        })
    }
}

/// Refuse a list no run could follow, in words the screen can show.
pub fn check(rules: &[Rule]) -> Result<(), String> {
    if rules.len() > MOST_RULES {
        return Err(format!("You can add up to {MOST_RULES} rules."));
    }
    let mut ids = HashSet::new();
    for rule in rules {
        if rule.id.trim().is_empty() || !ids.insert(rule.id.as_str()) {
            return Err("Each rule needs its own ID.".into());
        }
        if let Some(conditions) = &rule.conditions {
            conditions.validate()?;
        }
        if rule.amount == 0 || rule.days() > LONGEST_DAYS {
            return Err(format!("Age must be between 1 day and {} years.", LONGEST_DAYS / 365));
        }
    }
    Ok(())
}

pub fn rules(settings: &crate::db::Database) -> Result<Vec<Rule>, String> {
    let stored = settings.setting(RULES).map_err(|e| e.to_string())?;
    Ok(stored
        .and_then(|text| serde_json::from_str::<Vec<Rule>>(&text).ok())
        .unwrap_or_default())
}

pub fn save_rules(settings: &crate::db::Database, rules: &[Rule]) -> Result<(), String> {
    check(rules)?;
    let text = serde_json::to_string(rules).map_err(|e| e.to_string())?;
    settings
        .set_setting(RULES, (!rules.is_empty()).then_some(text.as_str()))
        .map_err(|e| e.to_string())
}

/// What the last run did, for the screen.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunReport {
    pub at: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub worktrees: Vec<Decision>,
    pub chats: usize,
    #[serde(default)]
    pub archived: usize,
    /// Tool outputs shortened.
    #[serde(default)]
    pub trimmed: usize,
    pub images: usize,
    pub files: usize,
    pub bytes: u64,
    /// Items a rule matched that could not be cleared, with the first reason.
    pub failed: usize,
    #[serde(default)]
    pub error: Option<String>,
    /// Chats left for the next run because one run clears only so many.
    #[serde(default)]
    pub remaining: usize,
}

pub fn last_run(settings: &crate::db::Database) -> Option<RunReport> {
    settings
        .setting(LAST_RUN)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
}

/// One chat as the plan sees it.
#[derive(Clone, Debug, Default)]
pub struct Chat {
    pub id: String,
    pub project_id: String,
    pub project_path: String,
    pub title: Option<String>,
    pub last_at: DateTime<Utc>,
    pub active: bool,
}

/// What one rule would do.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Effect {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub worktrees: Vec<Decision>,
    pub id: String,
    /// Chats the rule deletes or archives, or chats it removes from.
    pub chats: usize,
    /// Images or files removed, or tool outputs shortened.
    pub items: usize,
    /// About how many bytes it frees.
    pub bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub effects: Vec<Effect>,
    /// Chats to delete, oldest first.
    pub delete: Vec<String>,
    /// Chats to archive, oldest first.
    pub archive: Vec<String>,
    /// Archives to delete.
    pub drop: Vec<String>,
    /// Chats whose long tool output is shortened.
    pub trim: Vec<String>,
    /// Images or files to mark removed, through the chat's newest event.
    pub clear: Vec<(String, Kind, i64)>,
    /// Stored files no chat would show once the rest is done.
    pub free: Vec<String>,
}

/// Of the rules that apply to a chat, the one it is credited to: the youngest
/// age, then every project before one, then the first. A rule the screen calls
/// covered by another is then never the one credited, so its preview reads no
/// matches rather than taking the other's.
fn broadest(rules: &[Rule], applies: impl Fn(&Rule) -> bool) -> Option<usize> {
    rules
        .iter()
        .enumerate()
        .filter(|(_, rule)| applies(rule))
        .min_by_key(|(at, rule)| (rule.days(), rule.project_id.is_some(), *at))
        .map(|(at, _)| at)
}

fn applies(rule: &Rule, project: &str, last_at: DateTime<Utc>, now: DateTime<Utc>, id: &str, snapshot: &Snapshot) -> bool {
    rule.enabled
        && last_at < now - chrono::Duration::days(rule.days() as i64)
        && rule.project_id.as_ref().is_none_or(|p| p == project)
        && rule.conditions.as_ref().is_none_or(|c| c.exclusion(&snapshot.chat(id), false).is_none())
}

/// Decide what a list of rules does to the chats as they stand.
///
/// Rules that take whole chats out go first, so no other rule counts a chat
/// one of them removes; a chat goes to the broadest of them (`broadest`), so a
/// chat archived at thirty days is never deleted at ninety while it is still
/// in the record. Deleting rules then take archives of their age. Every other
/// rule works on the chats that are left.
pub fn plan(
    rules: &[Rule],
    chats: &[Chat],
    archived: &[ArchivedChat],
    indexed: &Indexed,
    sizes: &HashMap<String, u64>,
    now: DateTime<Utc>,
    snapshot: &Snapshot,
) -> Plan {
    let mut effects: Vec<Effect> = rules
        .iter()
        .map(|rule| Effect {
            id: rule.id.clone(),
            ..Effect::default()
        })
        .collect();
    let mut by_age: Vec<&Chat> = chats.iter().filter(|chat| !chat.active).collect();
    by_age.sort_by_key(|chat| chat.last_at);

    // Chats whose files no longer count as shown: deleted ones and deleted
    // archives. Archived chats keep theirs.
    let mut gone: HashSet<String> = HashSet::new();
    let mut moved: HashSet<String> = HashSet::new();
    let mut plan = Plan::default();
    // Which rule touched each file first, for crediting what it frees.
    let mut first_touch: HashMap<String, usize> = HashMap::new();
    let mut refs_by_chat: HashMap<&str, Vec<&super::storage_index::AssetRef>> = HashMap::new();
    for r in &indexed.refs {
        refs_by_chat.entry(r.session_id.as_str()).or_default().push(r);
    }
    for chat in &by_age {
        let Some(at) = broadest(rules, |rule| rule.delete.removes() && applies(rule, &chat.project_id, chat.last_at, now, &chat.id, snapshot))
        else {
            continue;
        };
        let bytes = indexed.chats.get(&chat.id).map_or(0, |(bytes, _)| (*bytes).max(0) as u64);
        effects[at].chats += 1;
        moved.insert(chat.id.clone());
        if rules[at].delete == Target::Archive {
            // The archive is compressed; most of the chat's room comes back.
            effects[at].bytes += bytes - bytes / 8;
            plan.archive.push(chat.id.clone());
            continue;
        }
        effects[at].bytes += bytes;
        gone.insert(chat.id.clone());
        plan.delete.push(chat.id.clone());
        for r in refs_by_chat.get(chat.id.as_str()).into_iter().flatten() {
            first_touch.entry(r.asset.clone()).or_insert(at);
        }
    }
    let mut old_archives: Vec<&ArchivedChat> = archived.iter().collect();
    old_archives.sort_by(|a, b| a.last_at.cmp(&b.last_at));
    for archive in old_archives {
        let Some(last_at) = DateTime::parse_from_rfc3339(&archive.last_at).ok().map(|at| at.with_timezone(&Utc)) else {
            continue;
        };
        let Some(at) =
            broadest(rules, |rule| rule.delete == Target::Chats && applies(rule, &archive.project_id, last_at, now, &archive.id, snapshot))
        else {
            continue;
        };
        effects[at].chats += 1;
        effects[at].bytes += archive.size;
        gone.insert(archive.id.clone());
        plan.drop.push(archive.id.clone());
        for asset in &archive.assets {
            first_touch.entry(asset.clone()).or_insert(at);
        }
    }

    let mut after = indexed.clone();
    for chat in &by_age {
        if moved.contains(&chat.id) {
            continue;
        }
        if let Some(at) =
            broadest(rules, |rule| rule.delete == Target::Output && applies(rule, &chat.project_id, chat.last_at, now, &chat.id, snapshot))
        {
            if let Some((events, bytes)) = indexed.trimmable.get(&chat.id).filter(|(events, _)| *events > 0) {
                effects[at].chats += 1;
                effects[at].items += *events as usize;
                effects[at].bytes += (*bytes).max(0) as u64;
                plan.trim.push(chat.id.clone());
            }
        }
        for kind in [Kind::Images, Kind::Files] {
            let Some(at) = broadest(rules, |rule| {
                rule.delete.kind() == Some(kind) && applies(rule, &chat.project_id, chat.last_at, now, &chat.id, snapshot)
            }) else {
                continue;
            };
            let through = indexed.chats.get(&chat.id).map_or(-1, |(_, through)| *through);
            let already = indexed.cleared.get(&(chat.id.clone(), kind)).copied();
            let shown: Vec<&String> = refs_by_chat
                .get(chat.id.as_str())
                .into_iter()
                .flatten()
                .filter(|r| Kind::of(&r.asset) == kind && already.is_none_or(|done| r.last_seq > done))
                .filter(|r| sizes.contains_key(&r.asset))
                .map(|r| &r.asset)
                .collect();
            if shown.is_empty() {
                continue;
            }
            effects[at].chats += 1;
            effects[at].items += shown.len();
            for asset in shown {
                first_touch.entry(asset.clone()).or_insert(at);
            }
            after.cleared.insert((chat.id.clone(), kind), through);
            plan.clear.push((chat.id.clone(), kind, through));
        }
    }

    let mut free: Vec<String> = first_touch
        .keys()
        .filter(|asset| sizes.contains_key(*asset) && !after.in_use(asset, &gone))
        .cloned()
        .collect();
    free.sort();
    for asset in &free {
        effects[first_touch[asset]].bytes += sizes[asset];
    }
    plan.free = free;
    plan.effects = effects;
    plan
}

/// Everything the plan and the storage screen read, gathered once.
pub struct Gathered {
    pub chats: Vec<Chat>,
    pub indexed: Indexed,
    /// The size of every stored file a chat or archive names.
    pub sizes: HashMap<String, u64>,
    /// Archived chats.
    pub archived: Vec<ArchivedChat>,
    /// The index was whole when read, so what it does not name is unused.
    pub complete: bool,
}

/// A chat in the list of the largest.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BigChat {
    pub id: String,
    pub title: Option<String>,
    pub project_id: String,
    pub last_at: String,
    /// Its events in the chat record.
    pub bytes: u64,
    /// Images and files only it shows.
    pub media: u64,
    pub active: bool,
}

/// Stored files no chat or archive of any copy shows.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Unused {
    pub files: usize,
    pub bytes: u64,
    /// Whether this copy may delete files from the store right now
    /// (`Cleaner::may_delete_files`).
    pub allowed: bool,
}

pub struct Cleaner {
    pub settings: Arc<crate::db::Database>,
    pub index: Arc<StorageIndex>,
    pub media: Option<PathBuf>,
    pub chats_db: PathBuf,
    /// Where archived chats are kept.
    pub archive: PathBuf,
    /// The installed copy's chat record, and whether the store is the one it
    /// shares with every copy; `None` when this copy is the installed one or
    /// its store is its own.
    owner: Option<PathBuf>,
    running: tokio::sync::Mutex<()>,
}

impl Cleaner {
    pub fn new(
        settings: Arc<crate::db::Database>,
        index: Arc<StorageIndex>,
        media: Option<PathBuf>,
        chats_db: PathBuf,
        archive: PathBuf,
    ) -> Self {
        let canonical = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let shared = media.is_some() && media == crate::identity::durable_presentation_media_dir();
        let owner = crate::identity::owner_chats_db()
            .filter(|owner| shared && canonical(owner) != canonical(&chats_db));
        Self {
            settings,
            index,
            media,
            chats_db,
            archive,
            owner,
            running: tokio::sync::Mutex::new(()),
        }
    }

    /// Whether this copy may delete files from the store: always, unless the
    /// store is shared with the installed copy and that copy has not said
    /// what it shows lately. A copy too old to say so would otherwise lose
    /// the images its chats show without anything saying it.
    pub fn may_delete_files(&self) -> bool {
        match (&self.owner, &self.media) {
            (Some(owner), Some(media)) => AssetReferences::beside(media).published_lately(owner, OWNER_FRESH),
            _ => true,
        }
    }

    /// The index caught up, the chats as they stand, every archived chat and
    /// the size of every stored file they name.
    /// `wait` holds until every chat is measured; without it a first fill is
    /// started in the background and what is measured so far is answered.
    pub(crate) async fn gather(&self, registry: &WorkbenchRegistry, wait: bool) -> Result<Gathered, String> {
        let index = self.index.clone();
        let chats_db = self.chats_db.clone();
        let media = self.media.clone();
        let archive = self.archive.clone();
        let active: HashSet<String> = registry.database().active_session_ids().await?.into_iter().collect();
        let (mut chats, indexed, sizes, archived, complete) = tokio::task::spawn_blocking(move || -> Result<_, String> {
            let refreshed = wait || index.filled();
            if refreshed {
                index.refresh()?;
            } else {
                index.fill_in_background();
            }
            let mut indexed = index.read()?;
            let archived = chat_store::archived_chats(&archive);
            indexed.archived = archived.iter().map(|a| (a.id.clone(), a.assets.clone())).collect();
            if let Some(media) = &media {
                shared_references(&index, media, &mut indexed, refreshed)?;
            }
            let chats = read_chats(&chats_db)?;
            let mut sizes = HashMap::new();
            if let Some(media) = media {
                let named = indexed.refs.iter().map(|r| &r.asset).chain(archived.iter().flat_map(|a| &a.assets));
                for asset in named {
                    if sizes.contains_key(asset) {
                        continue;
                    }
                    if let Some(meta) = super::storage_index::stored_file(&media, asset)
                        .and_then(|path| std::fs::metadata(path).ok())
                        .filter(|meta| meta.is_file())
                    {
                        sizes.insert(asset.clone(), meta.len());
                    }
                }
            }
            Ok((chats, indexed, sizes, archived, refreshed))
        })
        .await
        .map_err(|e| e.to_string())??;
        for chat in &mut chats {
            chat.active = chat.active || active.contains(&chat.id);
        }
        Ok(Gathered {
            chats,
            indexed,
            sizes,
            archived,
            complete,
        })
    }

    /// Catch the index up and write down what this copy shows. Blocking:
    /// the maintenance thread calls it (`job`).
    ///
    /// `published` is what the index and the archive looked like when the
    /// list was last written. While neither has moved the list is not read
    /// or compared again, only marked as still standing: on a store of tens
    /// of thousands of files the comparison reads the whole list.
    fn publish(&self, published: &mut Option<(u64, Option<std::time::SystemTime>)>) -> Result<(), String> {
        let Some(media) = self.media.as_deref() else {
            return Ok(());
        };
        self.index.refresh()?;
        let now = (self.index.changes(), std::fs::metadata(&self.archive).and_then(|m| m.modified()).ok());
        let copy = std::fs::canonicalize(self.index.chats_path()).unwrap_or_else(|_| self.index.chats_path().to_path_buf());
        if published.as_ref() == Some(&now) {
            return AssetReferences::beside(media).still_stands(&copy);
        }
        let mut indexed = self.index.read()?;
        indexed.archived = archived_assets(&self.archive);
        shared_references(&self.index, media, &mut indexed, true)?;
        *published = Some(now);
        Ok(())
    }

    /// One step of handing unused pages back, on the writer. Answers the
    /// pages left and the bytes the writer read and wrote for the step.
    async fn reclaim_step(registry: &WorkbenchRegistry) -> Result<(i64, u64), String> {
        let answer = registry
            .database()
            .maintenance(|store| {
                if !store.reclaims_space().map_err(|e| e.to_string())? {
                    return Ok(json!([0, 0]));
                }
                let before = crate::maintenance::thread_bytes();
                let left = store.reclaim(RECLAIM_STEP).map_err(|e| e.to_string())?;
                let spent = match (before, crate::maintenance::thread_bytes()) {
                    (Some(before), Some(now)) => now.saturating_sub(before),
                    _ => 0,
                };
                Ok(json!([left, spent]))
            })
            .await?;
        Ok((answer[0].as_i64().unwrap_or(0), answer[1].as_u64().unwrap_or(0)))
    }

    async fn evaluate(&self, registry: &WorkbenchRegistry, rules: &[Rule], execute: bool) -> Result<(Plan, Vec<Decision>), String> {
        check(rules)?;
        let now = Utc::now();
        let snapshot = if rules.iter().any(|r| r.enabled && (r.conditions.is_some() || r.delete == Target::Worktrees)) {
            Snapshot::read(registry).await?
        } else {
            Snapshot::default()
        };
        let mut plan = if rules.iter().any(|r| r.enabled && r.delete != Target::Worktrees) {
            let found = self.gather(registry, execute).await?;
            plan(rules, &found.chats, &found.archived, &found.indexed, &found.sizes, now, &snapshot)
        } else {
            plan(rules, &[], &[], &Indexed::default(), &HashMap::new(), now, &snapshot)
        };
        let decisions = cleanup_policy::storage(registry, &self.settings, &snapshot, rules, &mut plan.effects, execute, now).await?;
        Ok((plan, decisions))
    }

    pub async fn preview(&self, registry: &WorkbenchRegistry, rules: &[Rule]) -> Result<Vec<Effect>, String> {
        Ok(self.evaluate(registry, rules, false).await?.0.effects)
    }

    /// Follow the saved rules now. Refused while another run is going.
    pub async fn run(&self, registry: &WorkbenchRegistry) -> Result<RunReport, String> {
        let Ok(_running) = self.running.try_lock() else {
            return Err("A cleanup is already running.".into());
        };
        let rules = rules(&self.settings)?;
        let (plan, worktrees) = self.evaluate(registry, &rules, true).await?;
        let before = self.disk_bytes();
        let mut report = RunReport {
            worktrees,
            at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            ..RunReport::default()
        };
        for decision in &report.worktrees {
            if decision.action == "failed" {
                report.failed += 1;
                report.error.get_or_insert_with(|| decision.reason.clone());
            }
        }
        if rules.iter().any(|r| r.enabled && r.delete == Target::Worktrees)
            && !rules.iter().any(|r| r.enabled && r.delete != Target::Worktrees)
        {
            return self.record(report);
        }
        let fail = |report: &mut RunReport, error: String| {
            report.failed += 1;
            report.error.get_or_insert(error);
        };
        // Only a chat cleared counts against the run's number. A chat that
        // can't be cleared is passed over, not counted: when the oldest ones
        // all failed, every run tried the same ones again and cleared none.
        // Attempts are bounded too, so a provider that refuses everything
        // costs a run no more than twice its number.
        let chats = plan.delete.iter().map(|id| (id, true)).chain(plan.archive.iter().map(|id| (id, false)));
        let mut attempted = 0;
        for (id, delete) in chats {
            if report.chats + report.archived >= CHATS_PER_RUN || attempted >= 2 * CHATS_PER_RUN {
                break;
            }
            attempted += 1;
            let cleared = if delete {
                delete_chat(registry, id).await
            } else {
                self.archive_chat(registry, id).await
            };
            match (cleared, delete) {
                (Ok(()), true) => report.chats += 1,
                (Ok(()), false) => report.archived += 1,
                (Err(error), _) => fail(&mut report, error),
            }
        }
        report.remaining = (plan.delete.len() + plan.archive.len()).saturating_sub(attempted);
        for id in &plan.drop {
            match self.delete_archive(registry, id).await {
                Ok(()) => report.chats += 1,
                Err(error) => fail(&mut report, error),
            }
        }
        // Threads Codex's own agents began are no chat of the app's, so no
        // rule ever matches them; they go at the age the youngest rule that
        // removes chats names, and never without such a rule.
        let youngest = rules.iter().filter(|rule| rule.enabled && rule.delete.removes() && rule.conditions.is_none() && rule.project_id.is_none()).map(Rule::days).min();
        let codex_bytes = match youngest {
            Some(days) => {
                super::codex_sweep::sweep_every_home(registry, Duration::from_secs(u64::from(days) * 86_400)).await
            }
            None => 0,
        };
        for id in &plan.trim {
            let id = id.clone();
            let trimmed = registry
                .database()
                .maintenance(move |store| {
                    store
                        .trim_tool_output(&id)
                        .map(|(events, _)| json!(events))
                        .map_err(|e| e.to_string())
                })
                .await;
            match trimmed {
                Ok(events) => report.trimmed += events.as_u64().unwrap_or(0) as usize,
                Err(error) => fail(&mut report, error),
            }
        }
        let clear = plan.clear.clone();
        let index = self.index.clone();
        tokio::task::spawn_blocking(move || index.mark_cleared(&clear))
            .await
            .map_err(|e| e.to_string())??;
        let (images, files) = self.free_files(plan.free.iter().cloned().collect()).await?;
        // Files no chat shows any more, whatever left them: a person's own
        // deletes, or chats gone before the index knew them.
        let (swept_images, swept_files) = self.delete_unused(registry).await.unwrap_or_default();
        report.images = images + swept_images;
        report.files = files + swept_files;
        self.reclaim(registry).await;
        // The Codex homes are not among what `disk_bytes` measures; what the
        // sweep gave back is measured on their own files and added here.
        report.bytes = before.saturating_sub(self.disk_bytes()) + codex_bytes;
        self.record(report)
    }

    fn record(&self, report: RunReport) -> Result<RunReport, String> {
        let text = serde_json::to_string(&report).map_err(|e| e.to_string())?;
        self.settings
            .set_setting(LAST_RUN, Some(&text))
            .map_err(|e| e.to_string())?;
        tracing::info!(
            chats = report.chats,
            archived = report.archived,
            trimmed = report.trimmed,
            images = report.images,
            files = report.files,
            bytes = report.bytes,
            failed = report.failed,
            "storage cleanup ran"
        );
        Ok(report)
    }

    /// What the chat record, the archives and the store take together: what
    /// a run frees is this before less this after.
    fn disk_bytes(&self) -> u64 {
        record_bytes(&self.chats_db)
            + super::disk_usage::size_of(&self.archive)
            + self.media.as_deref().map_or(0, super::disk_usage::size_of)
    }

    /// Delete these stored files where no chat or archive of any copy still
    /// shows them, read again now so a file a chat began to show meanwhile is
    /// kept. Nothing is deleted while `may_delete_files` says no. How many
    /// images and other files went.
    pub async fn free_files(&self, candidates: HashSet<String>) -> Result<(usize, usize), String> {
        let Some(media) = self.media.clone() else {
            return Ok((0, 0));
        };
        if candidates.is_empty() || !self.may_delete_files() {
            return Ok((0, 0));
        }
        let index = self.index.clone();
        let archive = self.archive.clone();
        tokio::task::spawn_blocking(move || -> Result<_, String> {
            index.refresh()?;
            let mut now = index.read()?;
            now.archived = archived_assets(&archive);
            shared_references(&index, &media, &mut now, true)?;
            let (mut images, mut files) = (0, 0);
            for asset in candidates {
                if now.in_use(&asset, &HashSet::new()) {
                    continue;
                }
                let Some(path) = super::storage_index::stored_file(&media, &asset) else {
                    continue;
                };
                if std::fs::remove_file(&path).is_ok() {
                    match Kind::of(&asset) {
                        Kind::Images => images += 1,
                        Kind::Files => files += 1,
                    }
                }
            }
            Ok((images, files))
        })
        .await
        .map_err(|e| e.to_string())?
    }

    /// Stored files not used by any chat or archive, here or in any copy that
    /// says what it shows, and that have been in the store a while. Only
    /// counted once every chat is measured; before that, none.
    pub async fn unused(&self, found: &Gathered) -> Unused {
        let Some(media) = self.media.clone() else {
            return Unused::default();
        };
        // Read from a part-filled index, every file looks unused.
        if !found.complete {
            return Unused::default();
        }
        let allowed = self.may_delete_files();
        let indexed = found.indexed.clone();
        tokio::task::spawn_blocking(move || {
            let (files, bytes) = unused_files(&media, &indexed)
                .iter()
                .fold((0, 0), |(n, total), (_, size)| (n + 1, total + size));
            Unused { files, bytes, allowed }
        })
        .await
        .unwrap_or_default()
    }

    /// Delete every unused stored file (`unused`).
    pub async fn delete_unused(&self, registry: &WorkbenchRegistry) -> Result<(usize, usize), String> {
        let found = self.gather(registry, true).await?;
        let Some(media) = self.media.clone() else {
            return Ok((0, 0));
        };
        let indexed = found.indexed.clone();
        let candidates = tokio::task::spawn_blocking(move || unused_files(&media, &indexed))
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|(asset, _)| asset)
            .collect();
        self.free_files(candidates).await
    }

    /// Delete or archive chats manually, and free what only they showed.
    pub async fn clear_chats(&self, registry: &WorkbenchRegistry, ids: &[String], archive: bool) -> Result<Value, String> {
        let Ok(_running) = self.running.try_lock() else {
            return Err("A cleanup is already running.".into());
        };
        // Caught up first, so a chat just restored or written names its files.
        let index = self.index.clone();
        let indexed = tokio::task::spawn_blocking(move || -> Result<_, String> {
            index.refresh()?;
            index.read()
        })
        .await
        .map_err(|e| e.to_string())??;
        let mut done = 0;
        let mut error = None;
        for id in ids {
            let result = if archive {
                self.archive_chat(registry, id).await
            } else {
                delete_chat(registry, id).await
            };
            match result {
                Ok(()) => done += 1,
                Err(why) => {
                    error.get_or_insert(why);
                }
            }
        }
        if !archive {
            let gone: HashSet<&String> = ids.iter().collect();
            let candidates = indexed
                .refs
                .iter()
                .filter(|r| gone.contains(&r.session_id))
                .map(|r| r.asset.clone())
                .collect();
            self.free_files(candidates).await?;
        }
        self.reclaim(registry).await;
        Ok(json!({"done": done, "failed": ids.len() - done, "error": error}))
    }

    /// Put an archived chat back.
    pub async fn restore(&self, registry: &WorkbenchRegistry, id: &str) -> Result<(), String> {
        let id = id.to_string();
        let dir = self.archive.clone();
        registry
            .database()
            .maintenance(move |store| {
                store
                    .restore_session(&id, &dir)
                    .map(|()| Value::Null)
                    .map_err(|e| e.to_string())
            })
            .await
            .map(drop)
    }

    async fn archive_chat(&self, registry: &WorkbenchRegistry, id: &str) -> Result<(), String> {
        if registry.has_driver(id).await {
            return Err("The chat is open.".into());
        }
        let id = id.to_string();
        let dir = self.archive.clone();
        let at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        registry
            .database()
            .maintenance(move |store| {
                store
                    .archive_session(&id, &dir, &at)
                    .map(|_| Value::Null)
                    .map_err(|e| e.to_string())
            })
            .await
            .map(drop)
    }

    /// Delete an archive, and ask the chat's provider to delete its own copy
    /// as a person's delete would. The archive stays when the provider can't.
    pub async fn delete_archive(&self, registry: &WorkbenchRegistry, id: &str) -> Result<(), String> {
        let session = chat_store::archived_session(&self.archive, id)?;
        if let Some(external) = session.external_id.clone() {
            // A chat opened again since it was archived still uses the
            // provider's record; only the archive goes.
            let reopened = registry
                .database()
                .session_by_external_id(external.clone())
                .await?
                .is_some_and(|live| live.provider == session.provider);
            if !reopened {
                super::acp::client::delete_session(&session).await?;
                // As a person's delete does: Codex's own delete leaves the
                // thread's rows and files, and the archive goes either way.
                if session.provider == "codex" {
                    let home = registry.account_dir(&session.provider, session.profile.as_deref());
                    let thread = external.clone();
                    let forgotten = tokio::task::spawn_blocking(move || super::codex_sweep::forget_thread(&home, &thread))
                        .await
                        .map_err(|error| error.to_string())
                        .and_then(|forgotten| forgotten);
                    if let Err(error) = forgotten {
                        tracing::warn!(%error, id, "Codex thread not removed");
                    }
                }
            }
        }
        let assets: HashSet<String> = chat_store::archived_chats(&self.archive)
            .into_iter()
            .find(|a| a.id == id)
            .map(|a| a.assets.into_iter().collect())
            .unwrap_or_default();
        chat_store::drop_archive(&self.archive, id).map_err(|e| e.to_string())?;
        let gone = id.to_string();
        registry
            .database()
            .maintenance(move |store| store.unshelve(&gone).map(|()| Value::Null).map_err(|e| e.to_string()))
            .await?;
        self.free_files(assets).await?;
        Ok(())
    }

    /// Hand the chat record's unused pages back to the disk, a step at a
    /// time, after a cleanup the user asked for. Does nothing until the
    /// record has been shrunk once (`compact`).
    pub async fn reclaim(&self, registry: &WorkbenchRegistry) {
        loop {
            match Self::reclaim_step(registry).await {
                Ok((left, _)) if left > 0 => tokio::task::yield_now().await,
                Ok(_) => break,
                Err(error) => {
                    tracing::warn!(%error, "database space not reclaimed");
                    break;
                }
            }
        }
    }

    /// Shrink the chat record to what it holds, and from then on hand space
    /// back as it is freed. Refused while a chat is running: nothing can be
    /// written while it works, and on a large record that takes minutes.
    pub async fn compact(&self, registry: &WorkbenchRegistry) -> Result<Value, String> {
        let Ok(_running) = self.running.try_lock() else {
            return Err("A cleanup is already running.".into());
        };
        if !registry.database().active_session_ids().await?.is_empty() {
            return Err("Stop running chats first.".into());
        }
        let size = record_bytes(&self.chats_db);
        let unused = self.index.unused_chat_bytes().unwrap_or(0);
        // The rebuild writes a full copy beside the record, then the record
        // again through its log.
        let needed = 2 * size.saturating_sub(unused) + (1 << 30);
        if let Some(disk) = self.chats_db.parent().and_then(super::disk_usage::disk) {
            if disk.free < needed {
                return Err(format!(
                    "Not enough disk space. Compacting needs about {} free.",
                    words(needed)
                ));
            }
        }
        registry
            .database()
            .maintenance(|store| store.compact().map(|()| Value::Null).map_err(|e| e.to_string()))
            .await?;
        let after = record_bytes(&self.chats_db);
        Ok(json!({"before": size, "after": after}))
    }

    /// The largest chats, their own events and the files only they show.
    pub fn largest(found: &Gathered, most: usize) -> Vec<BigChat> {
        let mut shown_by: HashMap<&str, usize> = HashMap::new();
        for r in &found.indexed.refs {
            *shown_by.entry(r.asset.as_str()).or_default() += 1;
        }
        let mut media: HashMap<&str, u64> = HashMap::new();
        for r in &found.indexed.refs {
            let cleared = found
                .indexed
                .cleared
                .get(&(r.session_id.clone(), Kind::of(&r.asset)))
                .is_some_and(|through| r.last_seq <= *through);
            if cleared || shown_by[r.asset.as_str()] > 1 || found.indexed.elsewhere.contains(&r.asset) {
                continue;
            }
            *media.entry(r.session_id.as_str()).or_default() += found.sizes.get(&r.asset).copied().unwrap_or(0);
        }
        let mut chats: Vec<BigChat> = found
            .chats
            .iter()
            .map(|chat| BigChat {
                id: chat.id.clone(),
                title: chat.title.clone(),
                project_id: chat.project_id.clone(),
                last_at: chat.last_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                bytes: found.indexed.chats.get(&chat.id).map_or(0, |(bytes, _)| (*bytes).max(0) as u64),
                media: media.get(chat.id.as_str()).copied().unwrap_or(0),
                active: chat.active,
            })
            .collect();
        chats.sort_by_key(|chat| std::cmp::Reverse(chat.bytes + chat.media));
        chats.truncate(most);
        chats
    }
}

fn words(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
}

/// The files each archived chat names.
fn archived_assets(dir: &Path) -> HashMap<String, Vec<String>> {
    chat_store::archived_chats(dir)
        .into_iter()
        .map(|a| (a.id, a.assets))
        .collect()
}

/// Every stored file not in use and older than `UNUSED_AFTER`, with its size.
/// The chat record on disk, with what its log holds that is not yet in it.
fn record_bytes(path: &Path) -> u64 {
    let file = |path: &Path| std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut log = path.as_os_str().to_owned();
    log.push("-wal");
    file(path) + file(Path::new(&log))
}

fn unused_files(media: &Path, indexed: &Indexed) -> Vec<(String, u64)> {
    let now = std::time::SystemTime::now();
    // Found once: a store holds tens of thousands of files.
    let shown = indexed.shown(&HashSet::new());
    std::fs::read_dir(media)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            super::storage_index::stored_file(media, &name)?;
            // Before its size and age are read, which most files never need.
            if shown.contains(name.as_str()) {
                return None;
            }
            let meta = entry.metadata().ok().filter(|m| m.is_file())?;
            let age = meta.modified().ok().and_then(|at| now.duration_since(at).ok())?;
            (age >= UNUSED_AFTER).then_some((name, meta.len()))
        })
        .collect()
}

/// Publish what this copy shows, when its index is complete, and take in what
/// every other copy sharing the store shows, so neither plans to remove it.
fn shared_references(index: &StorageIndex, media: &Path, indexed: &mut Indexed, complete: bool) -> Result<(), String> {
    // A new installation has no media directory until its first upload.
    if !media.try_exists().map_err(|e| e.to_string())? { return Ok(()); }
    let references = AssetReferences::beside(media);
    let copy = std::fs::canonicalize(index.chats_path()).unwrap_or_else(|_| index.chats_path().to_path_buf());
    if complete {
        references.publish(&copy, indexed)?;
    }
    indexed.elsewhere = references.elsewhere(&copy)?;
    Ok(())
}

/// Delete one chat the way a person's own delete does, provider record and all.
async fn delete_chat(registry: &WorkbenchRegistry, id: &str) -> Result<(), String> {
    if registry.has_driver(id).await {
        return Err("The chat is open.".into());
    }
    let mut fields = Map::new();
    fields.insert("sessionId".into(), json!(id));
    registry
        .execute(&Command {
            kind: CommandKind::SessionDelete,
            fields,
        })
        .await
        .map(|_: Value| ())
}

fn open_read_only(path: &Path) -> Result<rusqlite::Connection, String> {
    let text = |e: rusqlite::Error| e.to_string();
    let connection = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(text)?;
    connection.busy_timeout(Duration::from_secs(10)).map_err(text)?;
    Ok(connection)
}

pub(crate) fn read_chats(path: &Path) -> Result<Vec<Chat>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = |e: rusqlite::Error| e.to_string();
    let connection = open_read_only(path)?;
    let mut statement = connection
        .prepare("SELECT id, project_id, project_path, title, state, last_active_at, last_spoke_at FROM session")
        .map_err(text)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        })
        .map_err(text)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(text)?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, project_id, project_path, title, state, active, spoke)| {
            let parse = |at: &str| DateTime::parse_from_rfc3339(at).ok().map(|at| at.with_timezone(&Utc));
            // The later of the two, so a chat is only ever judged older than
            // it is by neither.
            let last_at = [Some(active.as_str()), spoke.as_deref()]
                .into_iter()
                .flatten()
                .filter_map(parse)
                .max()?;
            Some(Chat {
                id,
                project_id,
                project_path,
                title,
                active: super::status::is_active(&state),
                last_at,
            })
        })
        .collect())
}

/// The maintenance job that keeps the storage index caught up, hands freed space
/// back and follows the user's rules about once a day. With no rule on it
/// removes nothing.
///
/// `runtime` is where the parts that go through the registry run; the job
/// waits for each from the maintenance thread, so they take their turn with every
/// other job.
pub fn job(
    cleaner: Arc<Cleaner>,
    registry: Arc<WorkbenchRegistry>,
    runtime: tokio::runtime::Handle,
) -> crate::maintenance::Job {
    let registry = Arc::downgrade(&registry);
    let mut published = None;
    crate::maintenance::Job::new("storage", LOOK_EVERY, move |pace| {
        let Some(registry) = registry.upgrade() else {
            return crate::maintenance::Turn::Done;
        };
        // Every copy says what it shows, rules or none, so a copy that does
        // clean up knows what to leave in the store they share.
        if let Err(error) = cleaner.publish(&mut published) {
            tracing::warn!(%error, "storage index out of date");
        }
        pace.settle();
        // Space a person's own deletes freed goes back to the disk too, a
        // step at a time and each step paid for.
        loop {
            match runtime.block_on(Cleaner::reclaim_step(&registry)) {
                Ok((left, spent)) => {
                    pace.spent(spent);
                    pace.settle();
                    if left <= 0 {
                        break;
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "database space not reclaimed");
                    break;
                }
            }
        }
        match rules(&cleaner.settings) {
            Ok(rules) if rules.iter().any(|rule| rule.enabled) => {}
            Ok(_) => return crate::maintenance::Turn::Done,
            Err(error) => {
                tracing::warn!(%error, "cleanup rules unreadable; nothing removed");
                return crate::maintenance::Turn::Done;
            }
        }
        let due = last_run(&cleaner.settings)
            .and_then(|run| DateTime::parse_from_rfc3339(&run.at).ok())
            .is_none_or(|at| Utc::now() - at.with_timezone(&Utc) >= RUN_EVERY);
        if due {
            if let Err(error) = runtime.block_on(cleaner.run(&registry)) {
                tracing::warn!(%error, "storage cleanup did not run");
            }
        }
        crate::maintenance::Turn::Done
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::actor::ChatDb;
    use crate::workbench::registry::{RegistryPaths, UnavailableFactory};
    use crate::workbench::storage_index::AssetRef;
    use crate::workbench::store::Session;
    use std::time::SystemTime;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.png";
    const F: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc.pdf";

    fn rule(id: &str, days: u32, delete: Target, project: Option<&str>) -> Rule {
        Rule {
            id: id.into(),
            enabled: true,
            amount: days,
            unit: Unit::Days,
            delete,
            project_id: project.map(String::from),
            conditions: None,
        }
    }

    fn chat(id: &str, project: &str, days_old: i64, now: DateTime<Utc>) -> Chat {
        Chat {
            id: id.into(),
            project_id: project.into(),
            last_at: now - chrono::Duration::days(days_old),
            ..Chat::default()
        }
    }

    fn refs(list: &[(&str, &str, i64)]) -> Indexed {
        let mut indexed = Indexed::default();
        for (asset, session, seq) in list {
            indexed.refs.push(AssetRef {
                asset: (*asset).into(),
                session_id: (*session).into(),
                last_seq: *seq,
            });
            let entry = indexed.chats.entry((*session).into()).or_insert((0, 0));
            entry.1 = entry.1.max(*seq);
        }
        indexed
    }

    fn archive(id: &str, days_old: i64, assets: &[&str], now: DateTime<Utc>) -> ArchivedChat {
        ArchivedChat {
            id: id.into(),
            project_id: "p".into(),
            last_at: (now - chrono::Duration::days(days_old)).to_rfc3339(),
            size: 7,
            assets: assets.iter().map(|a| a.to_string()).collect(),
            ..ArchivedChat::default()
        }
    }

    #[test]
    fn a_chat_archived_first_is_deleted_later_with_the_files_only_it_showed() {
        let now = Utc::now();
        let chats = vec![chat("recent", "p", 40, now), chat("shared", "p", 2, now)];
        let mut indexed = refs(&[(A, "recent", 1), (A, "shared", 1)]);
        indexed.chats.insert("recent".into(), (800, 1));
        indexed.archived.insert("old".into(), vec![B.into()]);
        let sizes = HashMap::from([(A.to_string(), 10), (B.to_string(), 20)]);
        let rules = vec![
            rule("delete", 365, Target::Chats, None),
            rule("archive", 30, Target::Archive, None),
        ];
        let archived = vec![archive("old", 400, &[B], now), archive("young", 100, &[], now)];
        let plan = plan(&rules, &chats, &archived, &indexed, &sizes, now, &Snapshot::default());
        assert_eq!(plan.archive, vec!["recent"]);
        assert!(plan.delete.is_empty());
        assert_eq!(plan.drop, vec!["old"]);
        // The archived chat keeps its image; the deleted archive frees its own.
        assert_eq!(plan.free, vec![B.to_string()]);
        assert_eq!(plan.effects[0], Effect { worktrees: Vec::new(), id: "delete".into(), chats: 1, items: 0, bytes: 27 });
        assert_eq!(plan.effects[1], Effect { worktrees: Vec::new(), id: "archive".into(), chats: 1, items: 0, bytes: 700 });
    }

    #[test]
    fn a_chat_is_credited_to_the_rule_that_covers_the_others() {
        let now = Utc::now();
        let chats = vec![chat("old", "p", 200, now), chat("mid", "p", 100, now)];
        let rules = vec![
            rule("in-p", 90, Target::Chats, Some("p")),
            rule("older", 180, Target::Chats, None),
            rule("all", 90, Target::Chats, None),
        ];
        let plan = plan(&rules, &chats, &[], &Indexed::default(), &HashMap::new(), now, &Snapshot::default());
        let credited: Vec<usize> = plan.effects.iter().map(|e| e.chats).collect();
        assert_eq!(credited, vec![0, 0, 2]);
    }

    #[test]
    fn chat_rules_go_first_and_a_shared_image_is_kept_while_a_chat_shows_it() {
        let now = Utc::now();
        let chats = vec![
            chat("old", "p", 100, now),
            chat("mid", "p", 40, now),
            chat("new", "p", 2, now),
        ];
        let indexed = refs(&[(A, "old", 3), (B, "old", 4), (A, "new", 1), (B, "mid", 2), (F, "mid", 5)]);
        let sizes = HashMap::from([(A.to_string(), 10), (B.to_string(), 20), (F.to_string(), 40)]);
        let rules = vec![
            rule("images", 30, Target::Images, None),
            rule("chats", 90, Target::Chats, None),
        ];
        let plan = plan(&rules, &chats, &[], &indexed, &sizes, now, &Snapshot::default());
        assert_eq!(plan.delete, vec!["old"]);
        // `old` belongs to the chat rule, so the images rule only takes `mid`.
        assert_eq!(plan.effects[0], Effect { worktrees: Vec::new(), id: "images".into(), chats: 1, items: 1, bytes: 0 });
        assert_eq!(plan.effects[1], Effect { worktrees: Vec::new(), id: "chats".into(), chats: 1, items: 0, bytes: 20 });
        // A is still shown by `new`; B has been removed from both chats that showed it;
        // the PDF is not an image.
        assert_eq!(plan.free, vec![B.to_string()]);
        assert_eq!(plan.clear, vec![("mid".to_string(), Kind::Images, 5)]);
    }

    #[test]
    fn a_rule_skips_open_chats_other_projects_and_turned_off_rules() {
        let now = Utc::now();
        let mut busy = chat("busy", "p", 50, now);
        busy.active = true;
        let chats = vec![busy, chat("other", "q", 50, now), chat("mine", "p", 50, now)];
        let mut off = rule("off", 1, Target::Chats, None);
        off.enabled = false;
        let rules = vec![off, rule("p-only", 30, Target::Chats, Some("p"))];
        let plan = plan(&rules, &chats, &[], &Indexed::default(), &HashMap::new(), now, &Snapshot::default());
        assert_eq!(plan.delete, vec!["mine"]);
        assert_eq!(plan.effects[0].chats, 0);
    }

    #[test]
    fn images_already_removed_are_not_counted_again() {
        let now = Utc::now();
        let mut indexed = refs(&[(A, "c", 2)]);
        indexed.cleared.insert(("c".into(), Kind::Images), 2);
        let sizes = HashMap::from([(A.to_string(), 10)]);
        let plan = plan(&[rule("i", 1, Target::Images, None)], &[chat("c", "p", 5, now)], &[], &indexed, &sizes, now, &Snapshot::default());
        assert_eq!(plan.effects[0].chats, 0);
        assert!(plan.clear.is_empty() && plan.free.is_empty());
    }

    #[test]
    fn a_list_with_a_zero_age_or_a_repeated_id_is_refused() {
        assert!(check(&[rule("a", 0, Target::Chats, None)]).is_err());
        assert!(check(&[rule("a", 1, Target::Chats, None), rule("a", 2, Target::Images, None)]).is_err());
        let mut long = rule("a", 122, Target::Chats, None);
        long.unit = Unit::Months;
        assert!(check(&[long]).is_err());
        assert!(check(&[rule("a", 30, Target::Chats, None)]).is_ok());
    }

    fn stage(dir: &Path) -> (ChatDb, WorkbenchRegistry, PathBuf, PathBuf) {
        let chats_db = dir.join("workbench.db");
        let database = ChatDb::open(&chats_db).unwrap();
        let media = dir.join("media");
        std::fs::create_dir_all(&media).unwrap();
        let paths = RegistryPaths {
            home: dir.to_path_buf(),
            system: std::collections::BTreeMap::from([("claude", dir.join("claude")), ("codex", dir.join("codex"))]),
            profiles: dir.join("profiles"),
            media: media.clone(),
        };
        let registry = WorkbenchRegistry::new(database.clone(), paths, Arc::new(UnavailableFactory));
        (database, registry, chats_db, media)
    }

    fn saved(dir: &Path, id: &str, external: Option<&str>) -> Session {
        Session {
            id: id.into(),
            provider: "claude".into(),
            external_id: external.map(String::from),
            project_id: "p".into(),
            project_path: dir.join("p").to_string_lossy().into(),
            cwd: dir.to_string_lossy().into(),
            model: None,
            permission_mode: "default".into(),
            effort: None,
            collaboration_mode: None,
            profile: None,
            title: Some("Big chat".into()),
            state: "dormant".into(),
            origin: "atelier".into(),
            created_at: "2026-01-01T00:00:00.000Z".into(),
            last_active_at: "2026-01-02T00:00:00.000Z".into(),
            last_spoke_at: None,
            begun_by: None,
            named_by_owner: false,
            auto_approve: false,
            parent_session_id: None,
            workers: None,
        }
    }

    fn cleaner(dir: &Path, chats_db: &Path, media: &Path) -> Cleaner {
        let settings = Arc::new(crate::db::Database::new_in_memory().unwrap());
        let index = Arc::new(StorageIndex::new(dir.join("storage.db"), chats_db.to_path_buf()));
        Cleaner::new(settings, index, Some(media.to_path_buf()), chats_db.to_path_buf(), dir.join("chat-archive"))
    }

    #[tokio::test]
    async fn deleting_an_archive_leaves_the_provider_record_a_reopened_chat_uses() {
        let dir = tempfile::tempdir().unwrap();
        let (database, registry, chats_db, media) = stage(dir.path());
        database.create_session(saved(dir.path(), "c", Some("thread-1"))).await.unwrap();
        let cleaner = cleaner(dir.path(), &chats_db, &media);
        let done = cleaner.clear_chats(&registry, &["c".into()], true).await.unwrap();
        assert_eq!(done["done"], 1, "{done}");
        // The provider's chat, taken in again under a new id.
        database.create_session(saved(dir.path(), "d", Some("thread-1"))).await.unwrap();

        // No provider here to ask: a delete request would fail the call.
        cleaner.delete_archive(&registry, "c").await.unwrap();
        assert!(chat_store::archived_chats(&cleaner.archive).is_empty());
        assert!(database.get_session("d".into()).await.unwrap().is_some());
    }

    /// A run takes the oldest chats first, so many at a time. A chat that
    /// can't be deleted must not use up that number: when the oldest ones all
    /// failed, every run tried the same ones again and nothing was cleared.
    #[tokio::test]
    async fn chats_that_cannot_be_deleted_do_not_hold_up_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let (database, registry, chats_db, media) = stage(dir.path());
        // A provider this app no longer has: its chats' records can't be
        // deleted, wherever the test runs.
        for n in 0..CHATS_PER_RUN {
            let mut stuck = saved(dir.path(), &format!("stuck-{n}"), Some(&format!("thread-{n}")));
            stuck.provider = "retired-provider".into();
            database.create_session(stuck).await.unwrap();
        }
        let mut free = saved(dir.path(), "free", None);
        free.last_active_at = "2026-01-03T00:00:00.000Z".into();
        database.create_session(free).await.unwrap();
        let cleaner = cleaner(dir.path(), &chats_db, &media);
        save_rules(&cleaner.settings, &[rule("old", 30, Target::Chats, None)]).unwrap();

        let report = cleaner.run(&registry).await.unwrap();

        assert!(database.get_session("free".into()).await.unwrap().is_none(), "{report:?}");
        assert_eq!(report.chats, 1, "{report:?}");
        assert_eq!(report.failed, CHATS_PER_RUN, "{report:?}");
    }

    #[tokio::test]
    async fn chats_archived_restored_and_deleted_by_hand_keep_and_free_the_right_files() {
        let dir = tempfile::tempdir().unwrap();
        let (database, registry, chats_db, media) = stage(dir.path());
        database.create_session(saved(dir.path(), "c", None)).await.unwrap();
        let shown: crate::workbench::protocol::Event = serde_json::from_value(serde_json::json!({
            "type": "notice", "sessionId": "c", "seq": 0, "at": "2026-01-01T00:00:00.000Z",
            "text": "z".repeat(200_000), "asset": A
        }))
        .unwrap();
        database.append(shown).await.unwrap();
        // An image the chat shows, and one nothing shows; both old enough.
        let old = SystemTime::now() - Duration::from_secs(30 * 86_400);
        for name in [A, B] {
            let path = media.join(name);
            std::fs::write(&path, b"image").unwrap();
            std::fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
        }

        let cleaner = cleaner(dir.path(), &chats_db, &media);
        let archive = cleaner.archive.clone();
        assert!(cleaner.may_delete_files());

        let found = cleaner.gather(&registry, true).await.unwrap();
        let largest = Cleaner::largest(&found, 10);
        assert_eq!(largest[0].id, "c");
        assert!(largest[0].bytes > 200_000);
        let unused = cleaner.unused(&found).await;
        assert_eq!((unused.files, unused.allowed), (1, true));

        // Archived: the chat leaves the list, its image stays through a sweep.
        let done = cleaner.clear_chats(&registry, &["c".into()], true).await.unwrap();
        assert_eq!(done["done"], 1, "{done}");
        assert_eq!(chat_store::archived_chats(&archive).len(), 1);
        assert!(database.get_session("c".into()).await.unwrap().is_none());
        assert_eq!(cleaner.delete_unused(&registry).await.unwrap(), (1, 0));
        assert!(media.join(A).exists());
        assert!(!media.join(B).exists());

        // Restored whole, image and all.
        cleaner.restore(&registry, "c").await.unwrap();
        assert!(database.get_session("c".into()).await.unwrap().is_some());
        assert!(chat_store::archived_chats(&archive).is_empty());
        assert!(media.join(A).exists());

        // Deleted manually: the image only it showed goes too.
        let done = cleaner.clear_chats(&registry, &["c".into()], false).await.unwrap();
        assert_eq!(done["done"], 1, "{done}");
        assert!(database.get_session("c".into()).await.unwrap().is_none());
        assert!(!media.join(A).exists());

        // The emptied database shrinks, and gives space back by itself after.
        let shrunk = cleaner.compact(&registry).await.unwrap();
        assert!(shrunk["after"].as_u64() < shrunk["before"].as_u64(), "{shrunk}");
        assert!(cleaner.index.reclaims());
    }

    /// A stored file name from a number, in the form the store uses.
    fn asset_named(n: usize, ext: &str) -> String {
        format!("{n:064x}.{ext}")
    }

    fn put_old(media: &Path, name: &str, days_old: u64) {
        let path = media.join(name);
        std::fs::write(&path, b"stored").unwrap();
        let at = SystemTime::now() - Duration::from_secs(days_old * 86_400);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(at).unwrap();
    }

    #[test]
    fn unused_files_are_exactly_the_old_stored_files_nothing_shows() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path();
        let shown = asset_named(1, "png");
        let unnamed = asset_named(2, "png");
        let archived_only = asset_named(3, "pdf");
        let cleared_only = asset_named(4, "png");
        let elsewhere_only = asset_named(5, "jpg");
        let young_unnamed = asset_named(6, "png");
        let pdf_where_images_cleared = asset_named(7, "pdf");
        let cleared_here_shown_there = asset_named(8, "webp");
        let named_again_after_clear = asset_named(9, "gif");
        for name in [
            &shown,
            &unnamed,
            &archived_only,
            &cleared_only,
            &elsewhere_only,
            &pdf_where_images_cleared,
            &cleared_here_shown_there,
            &named_again_after_clear,
        ] {
            put_old(media, name, 30);
        }
        put_old(media, &young_unnamed, 1);
        // Not a stored file's name, or not a file: never counted.
        put_old(media, "notes.txt", 30);
        std::fs::create_dir_all(media.join(asset_named(10, "png"))).unwrap();

        let missing = asset_named(11, "png");
        let mut indexed = refs(&[
            (shown.as_str(), "live", 5),
            (cleared_only.as_str(), "cleared", 3),
            (pdf_where_images_cleared.as_str(), "cleared", 3),
            (cleared_here_shown_there.as_str(), "cleared", 2),
            (cleared_here_shown_there.as_str(), "live", 1),
            (named_again_after_clear.as_str(), "cleared", 9),
            // Names a file the store does not hold.
            (missing.as_str(), "live", 2),
        ]);
        indexed.cleared.insert(("cleared".into(), Kind::Images), 4);
        indexed.archived.insert("kept".into(), vec![archived_only.clone()]);
        indexed.elsewhere.insert(elsewhere_only.clone());

        let mut found: Vec<(String, u64)> = unused_files(media, &indexed);
        found.sort();
        let mut expected = vec![(unnamed.clone(), 6), (cleared_only.clone(), 6)];
        expected.sort();
        assert_eq!(found, expected);
    }

    /// Run alone: `cargo test --lib -- --ignored --exact
    /// workbench::cleanup::tests::bench_unused_files_over_twenty_thousand_stored_files`.
    #[test]
    #[ignore]
    fn bench_unused_files_over_twenty_thousand_stored_files() {
        const FILES: usize = 20_000;
        const SHOWN: usize = 15_000;
        const ARCHIVED: usize = 300;
        const CHATS: usize = 3_000;
        const BUDGET_MS: f64 = 100.0;
        let ext = |n: usize| if n % 3 == 0 { "pdf" } else { "png" };
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path();
        for n in 0..FILES {
            put_old(media, &asset_named(n, ext(n)), 30);
        }
        // Each of the first 15,000 files is named by two chats (30,000 refs),
        // archived chats name the next 3,000, and nothing names the rest.
        let mut indexed = Indexed::default();
        for n in 0..SHOWN {
            for copy in 0..2 {
                let session = format!("chat-{}", (n * 2 + copy) % CHATS);
                indexed.refs.push(AssetRef {
                    asset: asset_named(n, ext(n)),
                    session_id: session.clone(),
                    last_seq: (n % 50) as i64 + 10,
                });
                indexed.chats.entry(session).or_insert((0, 60));
            }
        }
        for chat in 0..ARCHIVED {
            indexed.cleared.insert((format!("chat-{chat}"), Kind::Images), 5);
            let assets = (0..10).map(|k| SHOWN + chat * 10 + k).map(|n| asset_named(n, ext(n))).collect();
            indexed.archived.insert(format!("archived-{chat}"), assets);
        }
        let started = std::time::Instant::now();
        let unused = unused_files(media, &indexed);
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        println!("unused_ms={ms:.1}");
        assert_eq!(unused.len(), FILES - SHOWN - ARCHIVED * 10);
        assert!(ms <= BUDGET_MS, "unused_files took {ms:.1} ms, budget {BUDGET_MS} ms");
    }
}
