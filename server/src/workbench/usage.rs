//! When an account's plan is read, and what is shown when it cannot be. How a
//! provider is read is in its adapter (`provider_cli/usage.rs`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, FixedOffset};
use serde_json::Value;
use tokio::sync::Mutex;

use super::usage_stop;
use crate::provider_cli::usage::{Miss, PlanUsage, ResetOutcome, Usage};
use crate::provider_cli::Account;

/// How long what the usage was spent on stands. It covers a day and a week of
/// use, so an older one is still worth showing with a newer reading, but the
/// open view reads it again.
const BREAKDOWN_MAX_AGE: Duration = Duration::from_secs(30 * 60);

/// How long a reading stands for an account that is near its stop level, so
/// less usage can be spent past the level.
const NEAR_STOP_MAX_AGE: Duration = Duration::from_secs(60);

/// The longest an account is left alone: because its provider asked to wait,
/// because it could not be read, or because it has no figures to read.
const LONGEST_WAIT: Duration = Duration::from_secs(30 * 60);

/// One account's usage limit, under the provider it belongs to. A limit
/// belongs to a login, so nothing here is kept for a provider as a whole.
pub fn key(provider: &str, profile: &str) -> String {
    format!("{provider}/{profile}")
}

/// The last readings of every account, by [`key`].
#[derive(Clone, Default)]
pub struct Readings {
    kept: Arc<Mutex<HashMap<String, Kept>>>,
    /// Locked while an account is read, so callers that want the same account
    /// share one reading. Two accounts never wait for each other.
    reading: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
}

/// What is known of one account.
#[derive(Clone, Default)]
struct Kept {
    last: Option<(Instant, Value)>,
    /// The next caller needs a newer one than `last`, however new that is.
    outdated: bool,
    /// What its usage was spent on. Only the open view reads it, and every
    /// other reading borrows it.
    driving: Option<(Instant, Value)>,
    /// Until when the account is not read again, and why the last try showed
    /// nothing.
    waiting: Option<(Instant, String)>,
    /// How many readings failed since one worked. None while it is the
    /// provider that asked to wait.
    failures: u32,
}

impl Kept {
    /// Forget a wait that only came from failures. One the provider asked for
    /// stands: asking meanwhile keeps the refusal going.
    fn try_at_once(&mut self) {
        if self.failures > 0 {
            self.failures = 0;
            self.waiting = None;
        }
    }
}

/// Whom to read, and how.
pub struct Reader<'a> {
    pub provider: &'static dyn Usage,
    pub account: &'a Account,
    pub folder: &'a Path,
}

impl Readings {
    /// What one account has left of its plan. `opened` is when a person opened
    /// the view of it: they are also told what the usage was spent on, where
    /// the provider says it, and an account that had nothing to show is asked
    /// again.
    pub async fn of(&self, key: &str, reader: Reader<'_>, opened: Option<Instant>) -> Result<Value, String> {
        if let Some(standing) = self.standing(key, &reader, opened).await {
            return Ok(standing);
        }
        let reading = self.reading(key).await;
        let _reading = reading.lock().await;
        if let Some(standing) = self.standing(key, &reader, opened).await {
            return Ok(standing);
        }
        if opened.is_some() {
            self.keep(key, Kept::try_at_once).await;
        }
        let breakdown = opened.and_then(|_| reader.provider.breakdown().yes());
        let kept = self.kept.lock().await.get(key).cloned().unwrap_or_default();
        // The breakdown is a reading of the plan too. One without figures is
        // not shown: it would hide the known reading, and stand in for it later.
        let stale = kept.driving.as_ref().is_none_or(|(at, _)| at.elapsed() >= BREAKDOWN_MAX_AGE);
        let mut detailed = None;
        if let Some(breakdown) = breakdown.filter(|_| stale) {
            detailed = Some(breakdown.read(reader.account).await?).filter(|usage| usage.available);
        }
        let usage = match detailed {
            Some(usage) => {
                let usage = with_last_resets(as_json(usage)?, &kept);
                self.keep(key, |kept| kept.driving = Some((Instant::now(), usage["driving"].clone()))).await;
                usage
            }
            None => {
                let mut usage = self.plan(key, &reader, &kept).await?;
                if let Some((_, driving)) = &kept.driving {
                    usage["driving"] = driving.clone();
                }
                usage
            }
        };
        self.keep(key, |kept| {
            kept.last = Some((Instant::now(), usage.clone()));
            kept.outdated = false;
        })
        .await;
        Ok(usage)
    }

    /// The last reading, while it needs no newer one.
    async fn standing(&self, key: &str, reader: &Reader<'_>, opened: Option<Instant>) -> Option<Value> {
        let kept = self.kept.lock().await;
        let kept = kept.get(key)?;
        if opened.is_some() && reader.provider.breakdown().yes().is_some() && kept.driving.as_ref().is_none_or(|(at, _)| at.elapsed() >= BREAKDOWN_MAX_AGE) {
            return None;
        }
        let (at, usage) = kept.last.as_ref().filter(|_| !kept.outdated)?;
        let mut max_age = reader.provider.max_age();
        if usage["available"] != true {
            // It is signed out or has no plan, which only a person changes.
            if opened.is_some_and(|opened| *at < opened) {
                return None;
            }
            max_age = LONGEST_WAIT.max(max_age);
        } else if usage_stop::wants_fresh_reading(key, usage) {
            max_age = max_age.min(NEAR_STOP_MAX_AGE);
        }
        (at.elapsed() < max_age).then(|| usage.clone())
    }

    /// Read the plan, or show the newest reading there is.
    async fn plan(&self, key: &str, reader: &Reader<'_>, kept: &Kept) -> Result<Value, String> {
        let waiting = kept.waiting.as_ref().filter(|(until, _)| Instant::now() < *until);
        let why = match waiting {
            Some((_, why)) => why.clone(),
            None => match reader.provider.read(reader.account, reader.folder).await {
                Ok(usage) => {
                    self.keep(key, |kept| (kept.waiting, kept.failures) = (None, 0)).await;
                    return as_json(usage);
                }
                Err(Miss::Failed(why)) => {
                    let first = reader.provider.max_age();
                    let wait = first.saturating_mul(1 << kept.failures.min(16)).min(LONGEST_WAIT.max(first));
                    self.keep(key, |kept| {
                        kept.waiting = Some((Instant::now() + wait, why.clone()));
                        kept.failures += 1;
                    })
                    .await;
                    why
                }
                Err(Miss::Wait { after, why }) => {
                    // Asking again while refused keeps the refusal going, so
                    // wait at least as long as a reading stands.
                    let shortest = reader.provider.max_age();
                    let wait = after.unwrap_or(shortest).clamp(shortest, LONGEST_WAIT.max(shortest));
                    self.keep(key, |kept| (kept.waiting, kept.failures) = (Some((Instant::now() + wait, why.clone())), 0)).await;
                    why
                }
            },
        };
        // A last reading without figures is not one to fall back on.
        let last = kept.last.as_ref().map(|(_, usage)| usage).filter(|usage| usage["available"] == true);
        if let Some(saved) = reader.provider.saved(reader.folder) {
            let saved = with_last_resets(as_json(saved)?, kept);
            if last.is_none_or(|last| taken(&saved) > taken(last)) {
                return Ok(saved);
            }
        }
        last.cloned().ok_or(why)
    }

    /// Forget everything read on an account's old login.
    pub async fn forget(&self, key: &str) {
        let reading = self.reading(key).await;
        let _reading = reading.lock().await;
        self.kept.lock().await.remove(key);
    }

    /// Read the account again next time, whatever the last reading says.
    pub async fn read_again(&self, key: &str) {
        self.keep(key, |kept| {
            kept.last = None;
            kept.try_at_once();
        })
        .await;
    }

    /// Read the account again next time, and show the last reading when that
    /// fails.
    pub async fn outdate(&self, key: &str) {
        self.keep(key, |kept| {
            kept.outdated = true;
            kept.try_at_once();
        })
        .await;
    }

    /// Use one reset. Nothing reads the account meanwhile, so no reading taken
    /// half-way is kept.
    pub async fn reset(&self, key: &str, reader: Reader<'_>, id: &str, attempt: &str) -> Result<ResetOutcome, String> {
        let resets = reader.provider.reset().or_refuse()?;
        let reading = self.reading(key).await;
        let _reading = reading.lock().await;
        let outcome = resets.use_one(reader.account, reader.folder, id, attempt).await?;
        self.read_again(key).await;
        Ok(outcome)
    }

    async fn reading(&self, key: &str) -> Arc<Mutex<()>> {
        self.reading.lock().await.entry(key.to_string()).or_default().clone()
    }

    async fn keep(&self, key: &str, change: impl FnOnce(&mut Kept)) {
        change(self.kept.lock().await.entry(key.to_string()).or_default());
    }

    /// Stands in for a reading taken just now, in the tests of who is told.
    #[cfg(test)]
    pub(crate) async fn taken_now(&self, key: &str, usage: Value) {
        self.keep(key, |kept| kept.last = Some((Instant::now(), usage))).await;
    }

    /// An account that is being read for as long as the test holds this.
    #[cfg(test)]
    pub(crate) async fn being_read(&self, key: &str) -> tokio::sync::OwnedMutexGuard<()> {
        self.reading(key).await.lock_owned().await
    }
}

fn as_json(usage: PlanUsage) -> Result<Value, String> {
    serde_json::to_value(usage).map_err(|error| error.to_string())
}

/// Only an ordinary reading says what resets the account holds, so another one
/// shows the last known.
fn with_last_resets(mut usage: Value, kept: &Kept) -> Value {
    if usage["resets"].is_null() {
        usage["resets"] = kept.last.as_ref().map_or(Value::Null, |(_, last)| last["resets"].clone());
    }
    usage
}

fn taken(usage: &Value) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(usage["at"].as_str()?).ok()
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;

    use futures::future::BoxFuture;
    use serde_json::json;

    use super::*;
    use crate::provider_cli::usage::{Breakdown, Driving, PlanResets, PlanWindow, Reset, Resets, Severity};
    use crate::provider_cli::Support;

    const KEY: &str = "made-up/work";
    const LONG_AGO: Duration = Duration::from_secs(3600);

    /// What a provider answers next, and what it was asked.
    #[derive(Default)]
    struct Script {
        plan: StdMutex<Vec<Result<PlanUsage, Miss>>>,
        detailed: StdMutex<Vec<Result<PlanUsage, String>>>,
        saved: StdMutex<Option<PlanUsage>>,
        asked: StdMutex<Vec<&'static str>>,
        /// Locked by a test to keep a reading going.
        slow: Mutex<()>,
    }

    /// A provider whose readings stand for two minutes.
    struct Scripted(&'static Script);

    impl Usage for Scripted {
        fn max_age(&self) -> Duration {
            Duration::from_secs(120)
        }

        fn read<'a>(&'a self, _: &'a Account, _: &'a Path) -> BoxFuture<'a, Result<PlanUsage, Miss>> {
            Box::pin(async {
                self.0.asked.lock().unwrap().push("plan");
                let _slow = self.0.slow.lock().await;
                self.0.plan.lock().unwrap().pop().expect("the plan was read more often than the test expects")
            })
        }

        fn saved(&self, _: &Path) -> Option<PlanUsage> {
            self.0.saved.lock().unwrap().clone()
        }

        fn limits(&self) -> Support<()> {
            Support::Yes(&())
        }

        fn breakdown(&self) -> Support<dyn Breakdown> {
            Support::Yes(self.0)
        }

        fn reset(&self) -> Support<dyn Resets> {
            Support::Yes(self.0)
        }
    }

    impl Breakdown for Script {
        fn read<'a>(&'a self, _: &'a Account) -> BoxFuture<'a, Result<PlanUsage, String>> {
            Box::pin(async {
                self.asked.lock().unwrap().push("breakdown");
                self.detailed.lock().unwrap().pop().expect("the breakdown was read more often than the test expects")
            })
        }
    }

    impl Resets for Script {
        fn use_one<'a>(&'a self, _: &'a Account, _: &'a Path, _: &'a str, _: &'a str) -> BoxFuture<'a, Result<ResetOutcome, String>> {
            Box::pin(async {
                self.asked.lock().unwrap().push("reset");
                Ok(Reset::Reset.into())
            })
        }
    }

    /// One provider and what is kept of its accounts.
    #[derive(Clone)]
    struct Bench {
        script: &'static Script,
        provider: &'static Scripted,
        readings: Readings,
    }

    impl Bench {
        fn new() -> Self {
            let script: &'static Script = Box::leak(Box::default());
            Self { script, provider: Box::leak(Box::new(Scripted(script))), readings: Readings::default() }
        }

        fn reader(&self) -> Reader<'static> {
            Reader { provider: self.provider, account: &Account::System, folder: Path::new("") }
        }

        /// The next plan readings, first one first.
        fn answers(&self, plan: impl IntoIterator<Item = Result<PlanUsage, Miss>>) {
            let mut plan: Vec<_> = plan.into_iter().collect();
            plan.reverse();
            *self.script.plan.lock().unwrap() = plan;
        }

        async fn beat(&self) -> Result<Value, String> {
            self.readings.of(KEY, self.reader(), None).await
        }

        async fn open_view(&self) -> Result<Value, String> {
            self.readings.of(KEY, self.reader(), Some(Instant::now())).await
        }

        /// What the provider was asked since the last look.
        fn asked(&self) -> Vec<&'static str> {
            std::mem::take(&mut self.script.asked.lock().unwrap())
        }

        async fn change(&self, change: impl FnOnce(&mut Kept)) {
            self.readings.keep(KEY, change).await;
        }

        /// As if the last reading was taken this long ago.
        async fn age_last(&self, by: Duration) {
            self.change(|kept| kept.last.as_mut().unwrap().0 = Instant::now() - by).await;
        }
    }

    fn at(percent: f64, at: &str) -> PlanUsage {
        let window = PlanWindow {
            key: "today".into(),
            label: "Today".into(),
            chip: None,
            percent: Some(percent),
            resets_at: None,
            severity: Severity::Normal,
            span_seconds: None,
        };
        PlanUsage { available: true, windows: vec![window], ..PlanUsage::none(None, at.into()) }
    }

    fn spent(requests: i64) -> Vec<Driving> {
        vec![Driving { span: "day", requests, sessions: 1, traits: vec![], agents: vec![], skills: vec![], plugins: vec![], servers: vec![] }]
    }

    fn resets(available: i64) -> Option<PlanResets> {
        Some(PlanResets { available, items: vec![], blocked: None })
    }

    const EARLIER: &str = "2026-12-01T10:00:00+00:00";
    const LATER: &str = "2026-12-01T11:00:00+00:00";

    fn refused(after: Option<u64>) -> Result<PlanUsage, Miss> {
        Err(Miss::Wait { after: after.map(Duration::from_secs), why: "asked to wait".into() })
    }

    #[test]
    fn a_reading_is_filed_under_the_account_that_holds_it() {
        assert_eq!(key("a", "system"), "a/system");
        assert_ne!(key("a", "system"), key("a", "work"), "two accounts of one provider must not share a reading");
        assert_ne!(key("a", "work"), key("b", "work"), "two providers must not share a reading");
    }

    #[tokio::test]
    async fn callers_share_one_reading_of_an_account_and_never_wait_for_another() {
        let bench = Bench::new();
        bench.answers([Ok(at(40.0, EARLIER))]);
        let slow = bench.script.slow.lock().await;
        let ask = |bench: Bench| tokio::spawn(async move { bench.beat().await.unwrap() });
        let (first, second) = (ask(bench.clone()), ask(bench.clone()));
        tokio::time::timeout(Duration::from_secs(5), async {
            while bench.script.asked.lock().unwrap().is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();

        // Another account is read while that one is still answering.
        let other = Bench { readings: bench.readings.clone(), ..Bench::new() };
        other.answers([Ok(at(5.0, EARLIER))]);
        let work = tokio::time::timeout(Duration::from_secs(5), other.readings.of("made-up/other", other.reader(), None));
        assert_eq!(work.await.unwrap().unwrap()["windows"][0]["percent"], 5.0);
        assert!(!first.is_finished() && !second.is_finished());

        drop(slow);
        assert_eq!(first.await.unwrap(), second.await.unwrap());
        assert_eq!(bench.asked(), ["plan"], "two callers must share one reading");
    }

    #[tokio::test]
    async fn a_reading_stands_for_as_long_as_its_provider_says() {
        let bench = Bench::new();
        bench.answers([Ok(at(40.0, EARLIER)), Ok(at(41.0, LATER))]);
        bench.beat().await.unwrap();
        bench.age_last(Duration::from_secs(100)).await;
        assert_eq!(bench.beat().await.unwrap()["windows"][0]["percent"], 40.0);
        assert_eq!(bench.asked(), ["plan"]);
        bench.age_last(Duration::from_secs(130)).await;
        assert_eq!(bench.beat().await.unwrap()["windows"][0]["percent"], 41.0);
        assert_eq!(bench.asked(), ["plan"]);
    }

    #[tokio::test]
    async fn an_outdated_reading_is_taken_again_once_and_shown_when_that_fails() {
        let bench = Bench::new();
        bench.answers([Ok(at(40.0, EARLIER)), Ok(at(41.0, LATER)), Err(Miss::Failed("no answer".into()))]);
        for shown in [40.0, 41.0, 41.0] {
            bench.readings.outdate(KEY).await;
            assert_eq!(bench.beat().await.unwrap()["windows"][0]["percent"], shown);
            assert_eq!(bench.asked(), ["plan"]);
            bench.beat().await.unwrap();
            assert!(bench.asked().is_empty(), "the newer reading stands");
        }
    }

    #[tokio::test]
    async fn an_account_near_its_stop_level_is_read_again_after_a_minute() {
        let bench = Bench::new();
        let near = "made-up/near-its-level";
        usage_stop::watch_at(near, 80);
        bench.answers([Ok(at(79.0, EARLIER)), Ok(at(81.0, LATER))]);
        bench.readings.of(near, bench.reader(), None).await.unwrap();
        bench.readings.keep(near, |kept| kept.last.as_mut().unwrap().0 = Instant::now() - Duration::from_secs(70)).await;
        let read = bench.readings.of(near, bench.reader(), None).await.unwrap();
        assert_eq!(read["windows"][0]["percent"], 81.0);
    }

    #[tokio::test]
    async fn only_the_open_view_asks_what_the_usage_was_spent_on_and_later_readings_show_it() {
        let bench = Bench::new();
        bench.answers([Ok(PlanUsage { resets: resets(2), ..at(40.0, EARLIER) }), Ok(at(42.0, LATER))]);
        *bench.script.detailed.lock().unwrap() = vec![Ok(PlanUsage { driving: spent(7), ..at(41.0, LATER) })];

        assert_eq!(bench.beat().await.unwrap()["driving"], json!([]));
        assert_eq!(bench.asked(), ["plan"]);

        let opened = bench.open_view().await.unwrap();
        assert_eq!(opened["windows"][0]["percent"], 41.0);
        assert_eq!(opened["driving"][0]["requests"], 7);
        assert_eq!(opened["resets"]["available"], 2, "the last known resets stay");
        assert_eq!(bench.asked(), ["breakdown"], "the breakdown is a reading of the plan too");

        // The next reading borrows it, and so does a view opened again.
        bench.age_last(LONG_AGO).await;
        let later = bench.beat().await.unwrap();
        assert_eq!((&later["windows"][0]["percent"], &later["driving"][0]["requests"]), (&json!(42.0), &json!(7)));
        assert_eq!(bench.open_view().await.unwrap(), later);
        assert_eq!(bench.asked(), ["plan"]);

        // After half an hour the open view asks again, even over a new reading.
        bench.change(|kept| kept.driving.as_mut().unwrap().0 = Instant::now() - LONG_AGO).await;
        *bench.script.detailed.lock().unwrap() = vec![Ok(PlanUsage { driving: spent(9), ..at(43.0, LATER) })];
        assert_eq!(bench.open_view().await.unwrap()["driving"][0]["requests"], 9);
        assert_eq!(bench.asked(), ["breakdown"]);
    }

    /// A provider may keep refusing for as long as it is asked, so nothing is
    /// asked until it said it would answer.
    #[tokio::test]
    async fn a_refused_reading_waits_and_shows_the_newest_known_one() {
        let bench = Bench::new();
        let known = PlanUsage { resets: resets(1), ..at(20.0, EARLIER) };
        bench.answers([Ok(known), refused(Some(600)), Ok(at(60.0, LATER))]);
        bench.beat().await.unwrap();
        bench.asked();

        // The reading its own program saved is newer than the last one here.
        *bench.script.saved.lock().unwrap() = Some(at(41.0, LATER));
        bench.age_last(LONG_AGO).await;
        let shown = bench.beat().await.unwrap();
        assert_eq!(shown["windows"][0]["percent"], 41.0);
        assert_eq!(shown["resets"]["available"], 1, "the last known resets stay");
        assert_eq!(bench.asked(), ["plan"]);

        // An older saved one is not shown over it, and nothing is asked.
        *bench.script.saved.lock().unwrap() = Some(at(10.0, EARLIER));
        bench.age_last(LONG_AGO).await;
        assert_eq!(bench.beat().await.unwrap()["windows"][0]["percent"], 41.0);
        *bench.script.saved.lock().unwrap() = None;
        bench.age_last(LONG_AGO).await;
        assert_eq!(bench.beat().await.unwrap()["windows"][0]["percent"], 41.0);
        assert_eq!(bench.asked(), Vec::<&str>::new(), "the provider asked to wait");

        // Once the wait is over it is asked again.
        bench.change(|kept| kept.waiting.as_mut().unwrap().0 = Instant::now()).await;
        bench.age_last(LONG_AGO).await;
        assert_eq!(bench.beat().await.unwrap()["windows"][0]["percent"], 60.0);
        assert_eq!(bench.asked(), ["plan"]);
    }

    #[tokio::test]
    async fn a_wait_is_at_least_one_reading_and_at_most_half_an_hour() {
        for (said, least, most) in [(None, 110, 120), (Some(1), 110, 120), (Some(600), 590, 600), (Some(86_400), 1790, 1800)] {
            let bench = Bench::new();
            bench.answers([refused(said)]);
            assert_eq!(bench.beat().await, Err("asked to wait".into()));
            let (until, _) = bench.readings.kept.lock().await[KEY].waiting.clone().unwrap();
            let wait = until.duration_since(Instant::now()).as_secs();
            assert!((least..=most).contains(&wait), "{said:?} became {wait} s");
        }
    }

    /// Every reading starts the provider's program, and a page that is open
    /// asks for one every half minute.
    #[tokio::test]
    async fn a_failed_reading_is_tried_again_later_and_later() {
        let bench = Bench::new();
        let failed = || Err(Miss::Failed("no answer".to_string()));
        bench.answers((0..6).map(|_| failed()).chain([Ok(at(5.0, EARLIER)), failed()]));
        for minutes in [2, 4, 8, 16, 30, 30] {
            assert_eq!(bench.beat().await, Err("no answer".into()));
            assert_eq!(bench.beat().await, Err("no answer".into()));
            assert_eq!(bench.asked(), ["plan"], "asked again at the next beat");
            let (until, _) = bench.readings.kept.lock().await[KEY].waiting.clone().unwrap();
            let wait = until.duration_since(Instant::now()).as_secs();
            assert!((minutes * 60 - 10..=minutes * 60).contains(&wait), "waits {wait} s and not {minutes} min");
            bench.change(|kept| kept.waiting.as_mut().unwrap().0 = Instant::now()).await;
        }
        // One that worked starts the waits from the shortest again.
        assert_eq!(bench.beat().await.unwrap()["windows"][0]["percent"], 5.0);
        bench.age_last(LONG_AGO).await;
        bench.beat().await.unwrap();
        let (until, _) = bench.readings.kept.lock().await[KEY].waiting.clone().unwrap();
        assert!(until.duration_since(Instant::now()).as_secs() <= 120);
    }

    /// Nothing but a person signs an account in, or gives it a plan.
    #[tokio::test]
    async fn an_account_without_figures_is_asked_again_only_when_a_person_looks() {
        let bench = Bench::new();
        let none = || Ok(PlanUsage::none(None, EARLIER.into()));
        bench.answers([none(), none(), Err(Miss::Failed("no answer".into())), Ok(at(5.0, LATER))]);
        *bench.script.detailed.lock().unwrap() = vec![Ok(PlanUsage::none(None, EARLIER.into())); 3];
        bench.beat().await.unwrap();
        bench.age_last(Duration::from_secs(29 * 60)).await;
        bench.beat().await.unwrap();
        assert_eq!(bench.asked(), ["plan"], "asked again within half an hour");

        bench.open_view().await.unwrap();
        assert_eq!(bench.asked(), ["breakdown", "plan"], "a person looks");
        assert_eq!(bench.open_view().await, Err("no answer".into()));
        // A wait that came from a failure does not keep a person waiting.
        assert_eq!(bench.open_view().await.unwrap()["windows"][0]["percent"], 5.0);
    }

    /// A provider may answer without figures on an account at its limit. Shown,
    /// the plan chip would disappear for as long as the account is stopped.
    #[tokio::test]
    async fn an_answer_without_figures_never_replaces_a_known_reading() {
        let bench = Bench::new();
        let failed = || Err(Miss::Failed("no figures".to_string()));
        bench.answers([Ok(at(100.0, EARLIER)), failed(), failed(), failed()]);
        bench.beat().await.unwrap();

        // The open view's reading has none, and so has the plain one after it.
        let nothing = PlanUsage { driving: spent(7), ..PlanUsage::none(None, LATER.into()) };
        *bench.script.detailed.lock().unwrap() = vec![Ok(nothing)];
        bench.age_last(LONG_AGO).await;
        let opened = bench.open_view().await.unwrap();
        assert_eq!((&opened["available"], &opened["windows"][0]["percent"]), (&json!(true), &json!(100.0)));

        bench.age_last(LONG_AGO).await;
        let beat = bench.beat().await.unwrap();
        assert_eq!((&beat["available"], &beat["at"]), (&json!(true), &json!(EARLIER)));

        // A last reading without figures is not one to fall back on.
        let none = as_json(PlanUsage::none(None, LATER.into())).unwrap();
        bench.change(|kept| kept.last = Some((Instant::now() - LONG_AGO, none))).await;
        assert_eq!(bench.beat().await, Err("no figures".into()));
    }

    #[tokio::test]
    async fn using_a_reset_reads_the_account_again() {
        let bench = Bench::new();
        bench.answers([Ok(at(90.0, EARLIER)), Ok(at(0.0, LATER))]);
        bench.beat().await.unwrap();
        let outcome = bench.readings.reset(KEY, bench.reader(), "one", "attempt").await.unwrap();
        assert_eq!(outcome.outcome, Reset::Reset);
        assert_eq!(bench.beat().await.unwrap()["windows"][0]["percent"], 0.0);
        assert_eq!(bench.asked(), ["plan", "reset", "plan"]);
    }

    /// A new login may be another person's, so nothing of the old one stays.
    #[tokio::test]
    async fn a_new_login_starts_without_the_old_ones_readings() {
        let bench = Bench::new();
        bench.answers([Ok(PlanUsage { resets: resets(1), ..at(90.0, EARLIER) }), refused(None)]);
        bench.beat().await.unwrap();
        bench.readings.forget(KEY).await;
        assert_eq!(bench.beat().await, Err("asked to wait".into()));
        bench.readings.forget(KEY).await;
        bench.answers([Ok(at(1.0, LATER))]);
        assert_eq!(bench.beat().await.unwrap()["resets"], Value::Null);
    }
}
