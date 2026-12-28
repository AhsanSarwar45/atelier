//! Every request Sift makes to an AI: which agent answers it, and when it has
//! to wait for the account.

use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Local, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::settings::{Choice, Part};
use super::store::Store;
use super::{Sift, What};
use crate::ai_run::{self, FailureKind, Image, Request, Source, Tools};
use crate::workbench::limit_resume::lifts_at;
use crate::workbench::profiles::SYSTEM;
use crate::workbench::usage_stop::account_key;

/// One kind of request.
pub struct Step {
    /// As the record of the run names it.
    name: &'static str,
    part: Part,
    system: &'static str,
    schema: &'static str,
    seconds: u64,
    web: bool,
    most_effort: Option<&'static str>,
}

macro_rules! step {
    ($name:literal, $file:literal, $part:ident, $seconds:literal) => {
        Step {
            name: concat!("sift-", $name),
            part: Part::$part,
            system: include_str!(concat!("prompts/", $file, ".txt")),
            schema: include_str!(concat!("prompts/", $file, ".json")),
            seconds: $seconds,
            web: false,
            most_effort: None,
        }
    };
}

pub const PLAN: Step = step!("search-plan", "plan", Scoring, 600);
pub const SORT: Step = step!("sorting", "sort", Sorting, 240);
pub const READ: Step = step!("reading", "read", Scoring, 600);
pub const CHECK: Step = Step { web: true, most_effort: Some("medium"), ..step!("web-check", "check", Scoring, 600) };
pub const SCORE: Step = step!("score", "score", Scoring, 600);
pub const OWN: Step = step!("criteria", "own", Sorting, 240);
pub const VIEW: Step = step!("common-view", "view", Sorting, 240);
pub const TRANSLATE: Step = step!("translation", "translate", Translation, 240);
pub const HEADINGS: Step = step!("headings", "headings", Translation, 240);

const EFFORTS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

/// The time limit of a run in the tests.
static TEST_SECONDS: LazyLock<Option<u64>> = LazyLock::new(|| std::env::var("ATELIER_SIFT_TEST_AI_SECONDS").ok()?.parse().ok());

impl Step {
    pub fn schema(&self) -> Value {
        serde_json::from_str(self.schema).expect("Sift's schemas are valid")
    }

    fn effort(&self, chosen: Option<String>) -> Option<String> {
        let Some(most) = self.most_effort else { return chosen };
        let place = |name: &str| EFFORTS.iter().position(|effort| *effort == name);
        Some(chosen.filter(|chosen| place(chosen) <= place(most) && place(chosen).is_some()).unwrap_or_else(|| most.into()))
    }
}

/// Why a request was not answered.
#[derive(Clone, Debug, PartialEq)]
pub enum Stop {
    /// Something has to come back first: the account, the site or the connection.
    Wait,
    /// It was ended from outside, and is made again.
    Again,
    /// It failed by itself.
    Failed(String),
}

impl From<String> for Stop {
    fn from(message: String) -> Self {
        Stop::Failed(message)
    }
}

/// A request that was answered.
pub struct Answered {
    pub value: Value,
    pub sources: Vec<Source>,
    pub by: Choice,
}

/// An account that is left alone for a while.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Pause {
    until: f64,
    kind: String,
}

/// What Sift used of an account's weekly limit.
#[derive(Clone, Debug, Default)]
pub struct Share {
    read: f64,
    /// Empty when the account has no weekly reading.
    pub percent: Option<f64>,
    /// Videos scored since the week began.
    pub videos: i64,
    pub until: Option<f64>,
}

/// How long a reading of the weekly usage counts, in seconds.
const READING: f64 = 300.0;
/// How long an account that gave no time is left alone.
const REST: f64 = 1800.0;
const WEEK: f64 = 7.0 * 86400.0;
const PAUSES: &str = "pauses";

/// The limits of a whole account, without those of a single model.
fn limits(usage: &Value) -> impl Iterator<Item = &Value> {
    usage["windows"].as_array().into_iter().flatten().filter(|window| window["chip"].is_string())
}

pub struct Accounts {
    pauses: Mutex<BTreeMap<String, Pause>>,
    shares: Mutex<BTreeMap<String, Share>>,
    /// Locked while the usage is read, so that it is read once.
    reading: tokio::sync::Mutex<()>,
}

impl Accounts {
    pub fn open(store: &Store) -> Result<Self, String> {
        Ok(Self { pauses: Mutex::new(store.kept(PAUSES)?.unwrap_or_default()), shares: Mutex::default(), reading: tokio::sync::Mutex::new(()) })
    }
}

fn key(choice: &Choice) -> String {
    account_key(choice.provider.as_deref().unwrap_or_default(), choice.profile.as_deref())
}

fn moment(date: &Value) -> Option<f64> {
    Some(DateTime::parse_from_rfc3339(date.as_str()?).ok()?.timestamp_millis() as f64 / 1000.0)
}

impl Sift {
    /// Ask the agent chosen for `step`. `schema` replaces the step's own.
    pub async fn ask(&self, step: &Step, prompt: String, images: Vec<Vec<u8>>, schema: Option<Value>, asked: bool) -> Result<Answered, Stop> {
        let by = self.settings.now().agent(step.part).ok_or(Stop::Wait)?;
        let request = Request {
            provider: by.provider.clone(),
            profile: by.profile.clone(),
            model: by.model.clone(),
            effort: step.effort(by.effort.clone()),
            system: Some(step.system.into()),
            images: images.into_iter().map(|bytes| Image { media_type: "image/jpeg".into(), bytes }).collect(),
            schema: Some(schema.unwrap_or_else(|| step.schema())),
            tools: if step.web { Tools::Web } else { Tools::None },
            time_limit: Duration::from_secs(TEST_SECONDS.unwrap_or(step.seconds)),
            waited_for: asked,
            first_to_stop: true,
            ..Request::new(step.name, prompt)
        };
        let failure = match ai_run::run(Some(self.database.clone()), request).await {
            Ok(reply) => return Ok(Answered { value: reply.answer.unwrap_or_default(), sources: reply.sources, by }),
            Err(failure) => failure,
        };
        tracing::info!("Sift: {} was not answered: {:?}: {}", step.name, failure.kind, failure.message);
        let kind = match failure.kind {
            FailureKind::UsageLimit => "usageLimit",
            FailureKind::StopLevel => "stopLevel",
            FailureKind::SignedOut => "signedOut",
            FailureKind::Offline => "offline",
            FailureKind::Stopped => return Err(Stop::Again),
            FailureKind::TimedOut => return Err(Stop::Failed("The AI took too long to answer".into())),
            _ => return Err(Stop::Failed(failure.message)),
        };
        self.pause(&by, kind, failure.resets).await;
        Err(Stop::Wait)
    }

    /// Whether work for `part` can start now. `asked`: the user waits for it.
    pub async fn ready(&self, part: Part, asked: bool) -> bool {
        let settings = self.settings.now();
        let Some(choice) = settings.agent(part) else { return false };
        if self.paused(&choice).is_some() {
            return false;
        }
        asked || self.share(&choice).await.percent.is_none_or(|percent| percent < settings.usage.limit_percent)
    }

    fn paused(&self, choice: &Choice) -> Option<Pause> {
        let now = self.clock.now();
        self.accounts.pauses.lock().unwrap_or_else(PoisonError::into_inner).get(&key(choice)).filter(|pause| pause.until > now).cloned()
    }

    async fn pause(&self, choice: &Choice, kind: &str, resets: Option<String>) {
        let now = self.clock.now();
        let noticed = DateTime::<Utc>::from_timestamp_millis((now * 1000.0) as i64).unwrap_or_else(Utc::now);
        let said = resets.and_then(|resets| lifts_at(&json!({"resets": resets}), noticed, &Local)).map(|at| at.timestamp() as f64);
        let until = match said {
            None if kind == "usageLimit" => self.full_until(choice).await,
            said => said,
        };
        let rest = if kind == "offline" { 300.0 } else { REST };
        let until = until.filter(|until| *until > now).unwrap_or(now + rest);
        let locked = {
            let mut pauses = self.accounts.pauses.lock().unwrap_or_else(PoisonError::into_inner);
            pauses.retain(|_, pause| pause.until > now);
            pauses.insert(key(choice), Pause { until, kind: kind.into() });
            pauses.clone()
        };
        if let Err(error) = self.store.keep(PAUSES, &locked) {
            tracing::warn!("Sift: a pause was not saved: {error}");
        }
        self.tell(What::Status);
    }

    /// When the window that is used up starts again.
    async fn full_until(&self, choice: &Choice) -> Option<f64> {
        let usage = self.workbench.account_usage_now(choice.provider.as_deref()?, choice.profile.as_deref()).await.ok()?;
        limits(&usage)
            .filter(|window| window["percent"].as_f64().is_some_and(|percent| percent >= 99.5))
            .filter_map(|window| moment(&window["resetsAt"]))
            .reduce(f64::max)
    }

    /// Ask an account again at once: the user waits for its answer.
    pub fn try_account(&self, part: Part) {
        let Some(choice) = self.settings.now().agent(part) else { return };
        let mut pauses = self.accounts.pauses.lock().unwrap_or_else(PoisonError::into_inner);
        if pauses.remove(&key(&choice)).is_some() {
            if let Err(error) = self.store.keep(PAUSES, &*pauses) {
                tracing::warn!("Sift: a pause was not removed: {error}");
            }
            self.tell(What::Status);
        }
    }

    /// Sift's share of the account's weekly usage, read again when it is old.
    pub async fn share(&self, choice: &Choice) -> Share {
        let key = key(choice);
        let fresh = |share: &Share| (0.0..READING).contains(&(self.clock.now() - share.read));
        if let Some(share) = self.known_share(&key).filter(fresh) {
            return share;
        }
        let _reading = self.accounts.reading.lock().await;
        if let Some(share) = self.known_share(&key).filter(fresh) {
            return share;
        }
        let mut share = self.read_share(choice).await.unwrap_or_else(|error| {
            tracing::info!("Sift: the weekly usage of {key} was not read: {error}");
            Share::default()
        });
        share.read = self.clock.now();
        self.accounts.shares.lock().unwrap_or_else(PoisonError::into_inner).insert(key, share.clone());
        self.tell(What::Settings);
        self.tell(What::Status);
        share
    }

    fn known_share(&self, key: &str) -> Option<Share> {
        self.accounts.shares.lock().unwrap_or_else(PoisonError::into_inner).get(key).cloned()
    }

    async fn read_share(&self, choice: &Choice) -> Result<Share, String> {
        let provider = choice.provider.clone().unwrap_or_default();
        let usage = self.workbench.account_usage_now(&provider, choice.profile.as_deref()).await?;
        let Some(week) = limits(&usage).find(|window| window["spanSeconds"].as_f64() == Some(WEEK)) else { return Ok(Share::default()) };
        let (Some(percent), Some(until)) = (week["percent"].as_f64(), moment(&week["resetsAt"])) else { return Ok(Share::default()) };
        let began = super::clock::stamp(until - WEEK);
        let (ours, all): (i64, i64) = self.database.with(|db| {
            db.query_row(
                "SELECT COALESCE(SUM(CASE WHEN feature LIKE 'sift-%' THEN used END), 0), COALESCE(SUM(used), 0) FROM (
                     SELECT feature, COALESCE(input_tokens, 0) + COALESCE(output_tokens, 0) AS used FROM ai_run
                     WHERE provider = ?1 AND account = ?2 AND at >= ?3)",
                (&provider, choice.profile.as_deref().unwrap_or(SYSTEM), &began), |row| Ok((row.get(0)?, row.get(1)?)))
        })?;
        let chats = self.workbench.database().account_tokens(provider, choice.profile.clone(), began).await?;
        let share = if ours > 0 { percent * ours as f64 / (all + chats).max(1) as f64 } else { 0.0 };
        let videos = self.store.read(|db| db.query_row("SELECT count(*) FROM video WHERE judged >= ?1", [until - WEEK], |row| row.get(0)))?;
        Ok(Share { read: 0.0, percent: Some(share), videos, until: Some(until) })
    }

    /// Why scoring waits for the account, for the pages.
    pub fn notice(&self) -> Value {
        let settings = self.settings.now();
        for part in [Part::Scoring, Part::Sorting, Part::Translation] {
            let Some(choice) = settings.agent(part) else { continue };
            if let Some(pause) = self.paused(&choice) {
                return json!({"kind": pause.kind, "until": super::clock::stamp(pause.until), "provider": choice.provider, "profile": choice.profile});
            }
            let share = self.known_share(&key(&choice)).unwrap_or_default();
            if share.percent.is_some_and(|percent| percent >= settings.usage.limit_percent) {
                return json!({"kind": "weeklyShare", "until": share.until.map(super::clock::stamp), "provider": choice.provider, "profile": choice.profile});
            }
        }
        Value::Null
    }

    /// The weekly share as last read, for the settings page. An old reading
    /// is replaced after the answer.
    pub fn usage(self: &std::sync::Arc<Self>) -> Value {
        let settings = self.settings.now();
        let limit = settings.usage.limit_percent;
        let Some(choice) = settings.agent(Part::Scoring) else { return json!({"limitPercent": limit}) };
        let share = self.known_share(&key(&choice));
        if share.as_ref().is_none_or(|share| self.clock.now() - share.read >= READING) {
            let sift = self.clone();
            self.spawn(async move {
                sift.share(&choice).await;
            });
        }
        let known = share.is_some();
        let share = share.unwrap_or_default();
        json!({"limitPercent": limit, "known": known, "weeklyPercent": share.percent, "videos": share.videos, "until": share.until.map(super::clock::stamp)})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_web_check_never_thinks_harder_than_medium() {
        let effort = |chosen: Option<&str>| CHECK.effort(chosen.map(String::from));
        assert_eq!(effort(Some("high")).as_deref(), Some("medium"));
        assert_eq!(effort(None).as_deref(), Some("medium"));
        assert_eq!(effort(Some("low")).as_deref(), Some("low"));
        assert_eq!(SCORE.effort(Some("max".into())).as_deref(), Some("max"));
        for step in [PLAN, SORT, READ, CHECK, SCORE, OWN, VIEW, TRANSLATE, HEADINGS] {
            assert!(step.schema().is_object(), "{}", step.name);
        }
    }
}
