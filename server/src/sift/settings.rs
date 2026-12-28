//! What the user chose for Sift.

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::points::{self, Range};
use super::store::Store;
use crate::provider_cli::{self, one_shot::{ModelSize, OneShot}, ProviderId};

const NAME: &str = "settings";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub ai: Ai,
    pub paused: bool,
    /// Most videos scored a day.
    pub daily_limit: u32,
    /// How often topics are searched; 0 is never by itself.
    pub search_minutes: u32,
    /// The languages the user understands.
    pub languages: Vec<String>,
    /// What each criterion takes away at worst and adds at best.
    pub criteria: BTreeMap<String, Range>,
    /// What the player does with each kind of SponsorBlock segment: `skip`,
    /// `show` or `off`.
    pub segments: BTreeMap<String, String>,
    pub background_translation: bool,
    pub notifications: Notifications,
    pub usage: Usage,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Ai {
    pub scoring: Choice,
    pub sorting: Choice,
    pub translation: Choice,
}

/// An agent for one part of the work. What is empty follows scoring's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Choice {
    pub provider: Option<String>,
    pub profile: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Notifications {
    pub enabled: bool,
    pub from: f64,
    pub per_day: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Usage {
    /// The share of the account's weekly usage at which the background waits.
    pub limit_percent: f64,
}

impl Default for Settings {
    fn default() -> Self {
        let segments = [
            ("sponsor", "skip"), ("selfpromo", "skip"), ("interaction", "skip"), ("intro", "show"),
            ("outro", "show"), ("preview", "show"), ("filler", "off"), ("music_offtopic", "off"),
        ];
        Self {
            ai: Ai::default(),
            paused: false,
            daily_limit: 120,
            search_minutes: 60,
            languages: vec!["en".into()],
            criteria: points::defaults(),
            segments: segments.map(|(name, action)| (name.to_string(), action.to_string())).into(),
            background_translation: true,
            notifications: Notifications::default(),
            usage: Usage::default(),
        }
    }
}

impl Default for Notifications {
    fn default() -> Self {
        Self { enabled: true, from: 95.0, per_day: 3 }
    }
}

impl Default for Usage {
    fn default() -> Self {
        Self { limit_percent: 5.0 }
    }
}

/// A part of Sift's work that an AI does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Scoring,
    Sorting,
    Translation,
}

impl Part {
    /// How large a model it needs.
    fn size(self) -> ModelSize {
        match self {
            Part::Scoring => ModelSize::Large,
            Part::Sorting => ModelSize::Medium,
            Part::Translation => ModelSize::Small,
        }
    }
}

impl Settings {
    /// Whether the user understands `language` (`en`, `en-GB`).
    pub fn understands(&self, language: &str) -> bool {
        let base = |code: &str| code.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
        self.languages.iter().any(|known| base(known) == base(language))
    }

    /// The agent for `part`, or `None` while no model was chosen for it.
    pub fn agent(&self, part: Part) -> Option<Choice> {
        let main = &self.ai.scoring;
        let own = match part {
            Part::Scoring => main,
            Part::Sorting => &self.ai.sorting,
            Part::Translation => &self.ai.translation,
        };
        let follows = own.provider.is_none();
        let provider = own.provider.clone().or_else(|| main.provider.clone())?;
        if part == Part::Scoring {
            return main.model.is_some().then(|| main.clone());
        }
        let model = own.model.clone().or_else(|| usual(&provider, part.size()))?;
        Some(Choice { profile: if follows { main.profile.clone() } else { own.profile.clone() }, provider: Some(provider), model: Some(model), effort: own.effort.clone() })
    }
}

/// How a provider answers without a chat, if it can.
fn usable(provider: &str) -> Option<&'static dyn OneShot> {
    provider_cli::find(&ProviderId::stored(provider)).ok()?.one_shot().yes()
}

/// The model of a provider that Sift chooses by itself.
pub fn usual(provider: &str, size: ModelSize) -> Option<String> {
    usable(provider)?.model(size).map(String::from)
}

/// The agents that can do `part`, with the model Sift chooses by itself and the
/// ones it knows by name. Scoring needs one that reads images and names the
/// pages a search found.
pub fn offered(part: Part) -> Vec<Value> {
    provider_cli::all().iter()
        .filter_map(|cli| Some((cli.about().id, cli.one_shot().yes()?)))
        .map(|(provider, runs)| (provider, runs.supports(), runs.without_effort()))
        .filter(|(_, can, _)| part != Part::Scoring || can.images && can.web && can.sources && can.schema)
        .map(|(provider, can, without_effort)| {
            let mut models: Vec<_> = [ModelSize::Large, ModelSize::Medium, ModelSize::Small].into_iter().filter_map(|size| usual(provider, size)).collect();
            models.dedup();
            json!({"provider": provider, "images": can.images, "webSearch": can.sources, "models": models,
                "withoutEffort": without_effort, "model": usual(provider, part.size()), "effort": (part == Part::Scoring).then_some("high")})
        })
        .collect()
}

/// The settings in use. Reading them asks no database.
pub struct Current(RwLock<Arc<Settings>>);

impl Current {
    pub fn open(store: &Store) -> Result<Self, String> {
        Ok(Self(RwLock::new(Arc::new(store.kept(NAME)?.unwrap_or_default()))))
    }

    pub fn now(&self) -> Arc<Settings> {
        self.0.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Change what `changes` names and keep the rest.
    pub fn change(&self, store: &Store, changes: &Value) -> Result<Arc<Settings>, String> {
        let mut locked = self.0.write().unwrap_or_else(PoisonError::into_inner);
        let next = locked.with(changes)?;
        store.keep(NAME, &next)?;
        *locked = Arc::new(next);
        Ok(locked.clone())
    }

    /// The settings after `changes`, which are not kept yet.
    pub fn with(&self, changes: &Value) -> Result<Settings, String> {
        self.now().with(changes)
    }

    pub fn replace(&self, next: Settings) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(next);
    }
}

/// Keep `settings` as part of a larger change.
pub fn keep(db: &rusqlite::Transaction, settings: &Settings) -> Result<(), String> {
    let text = serde_json::to_string(settings).map_err(|error| error.to_string())?;
    db.execute("INSERT INTO setting VALUES (?1, ?2) ON CONFLICT DO UPDATE SET value = excluded.value", (NAME, text)).map(drop).map_err(|error| error.to_string())
}

impl Settings {
    pub fn with(&self, changes: &Value) -> Result<Self, String> {
        let mut whole = serde_json::to_value(self).map_err(|error| error.to_string())?;
        merge(&mut whole, changes);
        let next: Self = serde_json::from_value(whole).map_err(|error| format!("These settings are not valid: {error}"))?;
        next.check(self)?;
        Ok(next)
    }

    fn check(&self, before: &Settings) -> Result<(), String> {
        if let Some(provider) = self.ai.scoring.provider.as_deref().filter(|_| self.ai.scoring != before.ai.scoring) {
            if !offered(Part::Scoring).iter().any(|one| one["provider"] == provider) {
                return Err(format!("{provider} cannot score videos: scoring needs image input and web search."));
            }
        }
        for own in [&self.ai.sorting, &self.ai.translation] {
            if let Some(provider) = own.provider.as_deref() {
                if usable(provider).is_none() {
                    return Err(format!("{provider} cannot answer without a chat."));
                }
            }
        }
        if let Some((name, _)) = self.criteria.iter().find(|(name, range)| !points::known(name) || ![range.low, range.high].iter().all(|points| (-100.0..=100.0).contains(points))) {
            return Err(format!("The points of {name} are not between -100 and 100."));
        }
        if let Some((name, action)) = self.segments.iter().find(|(_, action)| !["skip", "show", "off"].contains(&action.as_str())) {
            return Err(format!("{action} is not an action for {name}."));
        }
        if !(0.0..=100.0).contains(&self.usage.limit_percent) || !(0.0..=100.0).contains(&self.notifications.from) {
            return Err("A percentage is not between 0 and 100.".into());
        }
        Ok(())
    }
}

/// Put `changes` into `whole`, object by object. `null` empties a value.
pub fn merge(whole: &mut Value, changes: &Value) {
    match (whole, changes) {
        (Value::Object(whole), Value::Object(changes)) => {
            for (name, change) in changes {
                merge(whole.entry(name.clone()).or_insert(Value::Null), change);
            }
        }
        (whole, change) => *whole = change.clone(),
    }
}
