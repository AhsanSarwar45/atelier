//! Turns stored judgements into one number.
//!
//! The model only supplies judgements. The arithmetic is here, so changing a
//! setting orders every video anew without asking the model again. Nothing is
//! rejected: a bad video has a low score.
//!
//! Every video starts at 50. Each criterion has a level from -1 to 1 and two
//! amounts that the user sets: `low`, the points at level -1, and `high`, the
//! points at level 1. A rating of 50 is level 0. A trait, such as background
//! music, has levels from 0 to 1, so only `high` applies to it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::clock;

const START: f64 = 50.0;

/// Judged from 0 to 100.
const RATINGS: [(&str, f64, f64); 11] = [
    // The main claim is established, and the video states the evidence against it.
    ("reasoning", -40.0, 15.0),
    // Filmed where it happens, with the people it is about, or shown by those who did the work.
    ("firsthand", -10.0, 20.0),
    // A month old or less, against four years or more.
    ("recency", -15.0, 10.0),
    // The claims are backed by primary sources, or by what the video shows.
    ("research", -15.0, 15.0),
    // How close the video's own sources are to where the information begins.
    ("sources", -15.0, 10.0),
    // The script is easy for a person to follow.
    ("flow", -15.0, 15.0),
    // Concrete and specific content for its length.
    ("insight", -10.0, 10.0),
    // The content itself is not sensationalised.
    ("calm", -5.0, 5.0),
    // Original, informative visuals.
    ("visuals", -5.0, 5.0),
    // The title matches the content; an honest one is expected, so it adds nothing.
    ("title", -5.0, 0.0),
    // The user's own ratings of the creator.
    ("creator", -10.0, 10.0),
];
const TRAITS: [(&str, f64); 4] = [
    // The script is AI-written word for word.
    ("ai", -50.0),
    // Background music competes with the narrator throughout.
    ("music", -5.0),
    // Constant loud sound effects.
    ("effects", -5.0),
    // The video is not about the topic.
    ("relevance", -50.0),
];

/// The points of a criterion at its worst and at its best.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Range {
    #[serde(serialize_with = "short")]
    pub low: f64,
    #[serde(serialize_with = "short")]
    pub high: f64,
}

/// Points as the user wrote them: 20, not 20.0.
fn short<S: serde::Serializer>(points: &f64, to: S) -> Result<S::Ok, S::Error> {
    if points.fract() == 0.0 { to.serialize_i64(*points as i64) } else { to.serialize_f64(*points) }
}

pub fn defaults() -> BTreeMap<String, Range> {
    let ratings = RATINGS.iter().map(|(name, low, high)| (name.to_string(), Range { low: *low, high: *high }));
    ratings.chain(TRAITS.iter().map(|(name, high)| (name.to_string(), Range { low: 0.0, high: *high }))).collect()
}

pub fn known(name: &str) -> bool {
    RATINGS.iter().any(|(known, ..)| *known == name) || TRAITS.iter().any(|(known, _)| *known == name)
}

/// One of the user's own criteria.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Own {
    pub id: String,
    pub text: String,
    pub points: f64,
}

/// What is known about one video.
#[derive(Clone, Debug, Default)]
pub struct Judged {
    /// The ratings of 100, `relevance` of 100 and `ai`, how sure it is that a
    /// machine wrote the script, of 100.
    pub levels: BTreeMap<String, f64>,
    /// `music` and `effects` of 100, when its sound was heard.
    pub sound: Option<Sound>,
    /// How well it matches each of the user's own criteria.
    pub own: BTreeMap<String, Match>,
    pub published: Option<String>,
    /// The sum of the user's ratings of the creator.
    pub creator: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sound {
    pub music: f64,
    pub effects: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Match {
    #[serde(rename = "match")]
    pub level: f64,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Points {
    pub total: f64,
    pub points: BTreeMap<String, f64>,
    /// (the criterion's ID, its points)
    pub own: Vec<(String, f64)>,
}

/// How much of the deduction applies to each way of using AI. Using it for an
/// outline or for direction is fine; reading its output aloud is not. A weak
/// suspicion counts very little.
pub fn ai_level(usage: &str, confidence: f64) -> f64 {
    let share = match usage {
        "assisted" => 0.15,
        "partly_verbatim" => 0.6,
        "verbatim" => 1.0,
        _ => 0.0,
    };
    100.0 * share * (confidence.clamp(0.0, 100.0) / 100.0).powf(1.5)
}

/// 100 up to a month, 50 at one year, 0 from four years.
fn recency(published: Option<&str>, now: f64) -> Option<f64> {
    let years = clock::days_since(published?, now)?.max(1.0) / 365.0;
    let level = -years.ln() / if years < 1.0 { (365.0_f64 / 30.0).ln() } else { 4.0_f64.ln() };
    Some((50.0 + 50.0 * level.clamp(-1.0, 1.0)).round_ties_even())
}

/// One decimal, as Python rounds it, so that imported scores stay the same.
fn rounded(value: f64) -> f64 {
    format!("{value:.1}").parse::<f64>().unwrap_or(value) + 0.0
}

/// The level of each criterion that applies, from -1 to 1. A video whose
/// sound was not heard has no sound levels.
fn levels(judged: &Judged, now: f64) -> Vec<(&'static str, f64)> {
    let mut found: Vec<_> = RATINGS.iter().filter_map(|(name, ..)| {
        let rating = match *name {
            "recency" => recency(judged.published.as_deref(), now)?,
            "creator" => return Some((*name, (judged.creator / 2.0).clamp(-1.0, 1.0))),
            name => *judged.levels.get(name)?,
        };
        Some((*name, (rating - 50.0) / 50.0))
    }).collect();
    let level = |name| judged.levels.get(name).copied().unwrap_or_default() / 100.0;
    found.push(("ai", level("ai")));
    found.push(("relevance", 1.0 - level("relevance")));
    if let Some(sound) = &judged.sound {
        found.push(("music", sound.music / 100.0));
        found.push(("effects", sound.effects / 100.0));
    }
    found
}

pub fn score(judged: &Judged, criteria: &BTreeMap<String, Range>, own: &[Own], now: f64) -> Points {
    let usual = defaults();
    let mut points = BTreeMap::new();
    for (name, level) in levels(judged, now) {
        let range = criteria.get(name).or_else(|| usual.get(name)).copied().unwrap_or_default();
        points.insert(name.to_string(), rounded(if level > 0.0 { level * range.high } else { -level * range.low }));
    }
    let own: Vec<_> = own.iter().filter(|one| one.points != 0.0)
        .filter_map(|one| Some((one.id.clone(), rounded(one.points * judged.own.get(&one.id)?.level / 100.0))))
        .collect();
    let total = START + points.values().sum::<f64>() + own.iter().map(|(_, points)| points).sum::<f64>();
    Points { total: rounded(total.clamp(0.0, 100.0)), points, own }
}

/// The score without the topic and the date, which describe the video and
/// not its creator.
pub fn merit(judged: &Judged, criteria: &BTreeMap<String, Range>, own: &[Own], now: f64) -> f64 {
    let mut judged = Judged { published: None, creator: 0.0, ..judged.clone() };
    judged.levels.insert("relevance".into(), 100.0);
    score(&judged, criteria, own, now).total
}
