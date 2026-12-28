//! How tiring a video's sound is: loud music behind the speech, and frequent
//! sound effects. An AI cannot hear it, so it is measured on this computer.
//!
//! The voice in up to three short clips is separated from the rest, and the
//! two are compared. A lecture hall has coughs and applause too, so both
//! count only as far as the tagger thinks that sound was added.

use std::sync::Arc;

use serde::Serialize;
use serde_json::{json, Value};

use super::ai::Stop;
use super::jobs::Ended;
use super::sources::limiter::Turn;
use super::sources::{Found, Trouble};
use super::{ffmpeg, streams, Sift, What};

const RATE: usize = 44_100;
/// The length of a clip, in seconds.
const CLIP: f64 = 25.0;
/// Where the clips are, of the video's length.
const PLACES: [f64; 3] = [0.2, 0.5, 0.8];
/// The separation garbles the first and last instants of a clip.
const EDGE: usize = RATE / 2;
/// 10 ms, the unit of every comparison.
const STEP: usize = RATE / 100;
/// Quieter sounds are hardly noticed, in dB relative to the speech.
const EFFECT: f64 = -24.0;
/// How often the measurement of one video is tried.
const TRIES: i64 = 4;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Clip {
    at: f64,
    seconds: f64,
    added: f64,
    music_db: Option<f64>,
    effects: Vec<f64>,
}

fn tenth(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn db(mean: f64) -> f64 {
    10.0 * (mean + 1e-10).log10()
}

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, many) = values.fold((0.0, 0.0), |(sum, many), value| (sum + value, many + 1.0));
    if many > 0.0 { sum / many } else { 0.0 }
}

/// The value below which `share` of the values lie, between its neighbours.
fn percentile(values: &[f64], share: f64) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let place = share * (sorted.len() - 1) as f64;
    let (low, high) = (sorted[place.floor() as usize], sorted[place.ceil() as usize]);
    low + (high - low) * place.fract()
}

/// The power of each frequency of 512 samples.
fn spectrum(window: &[f64; 512]) -> [f64; 257] {
    let (mut re, mut im) = (*window, [0.0; 512]);
    for at in 0..512usize {
        let other = at.reverse_bits() >> (usize::BITS - 9);
        if at < other {
            re.swap(at, other);
        }
    }
    let mut size = 2;
    while size <= 512 {
        let half = size / 2;
        for k in 0..half {
            let (sin, cos) = (-2.0 * std::f64::consts::PI * k as f64 / size as f64).sin_cos();
            for start in (k..512).step_by(size) {
                let (a, b) = (start, start + half);
                let (x, y) = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                (re[a], im[a]) = (re[a] + x, im[a] + y);
            }
        }
        size *= 2;
    }
    std::array::from_fn(|at| re[at] * re[at] + im[at] * im[at])
}

/// The level above 1.5 kHz every 10 ms, where clicks and whooshes stand out.
fn treble(sound: &[f32], steps: usize) -> Vec<f64> {
    let hann: [f64; 512] = std::array::from_fn(|at| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * at as f64 / 511.0).cos());
    (0..steps).map(|step| {
        let window = std::array::from_fn(|at| (step * STEP + at).checked_sub(256).and_then(|at| sound.get(at)).map_or(0.0, |value| f64::from(*value)) * hann[at]);
        10.0 * (spectrum(&window)[18..].iter().sum::<f64>() / 512.0 / 256.0 * 2.67 + 1e-10).log10()
    }).collect()
}

/// How far everything else stays below the voice, in dB, and when each sound
/// effect is. `None` when nobody speaks.
fn compare(voice: &[f32], rest: &[f32]) -> Option<(f64, Vec<f64>)> {
    let steps = voice.len().min(rest.len()) / STEP;
    if steps < 100 {
        return None;
    }
    let power = |sound: &[f32]| -> Vec<f64> { sound.chunks_exact(STEP).take(steps).map(|step| mean(step.iter().map(|value| f64::from(*value).powi(2)))).collect() };
    let (v, r) = (power(voice), power(rest));
    let smooth: Vec<f64> = (0..steps).map(|at| v[at.saturating_sub(15)..(at + 15).min(steps)].iter().sum::<f64>() / 30.0).collect();
    let least = percentile(&smooth, 0.95) / 100.0;
    let talking: Vec<usize> = (0..steps).filter(|at| smooth[*at] > least).collect();
    if talking.is_empty() {
        return None;
    }
    let speech = db(mean(talking.iter().map(|at| v[*at])));
    let below = speech - db(mean(talking.iter().map(|at| r[*at])));
    if speech < -45.0 || below < -3.0 {
        return None;
    }
    let (a, b) = (treble(rest, steps), treble(voice, steps));
    let usual = |at: usize| {
        let around: Vec<f64> = (0..101).map(|n| a[(at + n).saturating_sub(50).min(steps - 1)]).collect();
        percentile(&around, 0.5)
    };
    let effects = (6..steps - 6).filter(|&at| {
        let highest = |range: std::ops::Range<usize>| a[range].iter().copied().fold(f64::MIN, f64::max);
        // The first of several that are the same.
        let peak = a[at] > highest(at.saturating_sub(8)..at) && a[at] >= highest(at..(at + 9).min(steps));
        let least = a[at - 6..at].iter().copied().fold(f64::MAX, f64::min);
        peak && a[at] > speech + EFFECT && a[at] > b[at] - 3.0 && a[at] - least > 10.0 && a[at] > usual(at) + 12.0
    }).map(|at| at as f64 / 100.0).collect();
    Some((below, effects))
}

/// 0 when music is absent or well under the voice (26 dB), 1 when it
/// competes with it (8 dB).
fn music_level(below: f64) -> f64 {
    let x = ((26.0 - below) / 18.0).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// 0 up to 2 a minute, 1 from 12 a minute.
fn effects_level(a_minute: f64) -> f64 {
    ((a_minute - 2.0) / 10.0).clamp(0.0, 1.0)
}

/// What the points and the sound report are made of.
fn summary(clips: &[Clip]) -> Value {
    let spoken: Vec<(&Clip, f64)> = clips.iter().filter_map(|clip| Some((clip, clip.music_db?))).collect();
    if spoken.is_empty() {
        return json!({"music": 0, "effects": 0, "musicDb": null, "perMinute": null, "clips": clips});
    }
    let rate = 60.0 * spoken.iter().map(|(clip, _)| clip.effects.len() as f64 * clip.added).sum::<f64>() / spoken.iter().map(|(clip, _)| clip.seconds).sum::<f64>().max(1.0);
    json!({
        "music": (100.0 * mean(spoken.iter().map(|(clip, below)| music_level(*below) * clip.added))).round(),
        "effects": (100.0 * effects_level(rate)).round(),
        "musicDb": tenth(mean(spoken.iter().map(|(_, below)| *below))),
        "added": (mean(spoken.iter().map(|(clip, _)| clip.added)) * 100.0).round() / 100.0,
        "perMinute": tenth(rate), "clips": clips,
    })
}

impl Sift {
    async fn measure(&self, found: &Found) -> Result<Value, Stop> {
        let desk = self.desk()?;
        let (Some(track), Some(part)) = (found.sound(0), found.parts.first()) else { return Err(Stop::Failed("This video has no sound".into())) };
        let stop = |trouble: Trouble| if matches!(trouble, Trouble::Offline(_)) { Stop::Wait } else { Stop::Failed(trouble.text().into()) };
        let pieces = streams::pieces(self, found, track).await.map_err(stop)?;
        let source = desk.file("source");
        if pieces.is_none() {
            streams::save(self, found, track, &source).await.map_err(stop)?;
        }
        let mut clips: Vec<Clip> = Vec::new();
        for place in PLACES {
            let begin = place * (part.seconds - CLIP).max(0.0);
            // What is fetched begins at the start of a piece.
            let (from, input) = match &pieces {
                None => (begin, source.clone()),
                Some(pieces) => {
                    let first = pieces.iter().rposition(|piece| piece.start <= begin).unwrap_or(0);
                    let last = pieces.iter().position(|piece| piece.end >= begin + CLIP).unwrap_or(pieces.len().saturating_sub(1));
                    let Some((first, last)) = pieces.get(first).zip(pieces.get(last)) else { continue };
                    let init = streams::place(self, found, track).await.map_err(stop)?.init;
                    let mut file = streams::bytes(self, found, track, 0, init - 1).await.map_err(stop)?.to_vec();
                    file.extend_from_slice(&streams::bytes(self, found, track, first.first, last.last).await.map_err(stop)?);
                    let input = desk.file("input");
                    tokio::fs::write(&input, file).await.map_err(|error| error.to_string())?;
                    (first.start, input)
                }
            };
            if clips.last().is_some_and(|clip| from <= clip.at) {
                continue; // The video is so short that the clips are the same.
            }
            let clip = desk.file("clip.wav");
            let (input, skip) = (format!("file:{}", input.display()), if pieces.is_none() { from } else { 0.0 }.to_string());
            ffmpeg::run(&["-ss", &skip, "-i", &input, "-vn", "-t", &CLIP.to_string(), "-ar", "44100", "-ac", "2", "-y", &format!("file:{}", clip.display())], None, 60).await?;
            let seconds = ffmpeg::samples(&clip, 8000).await?.len() as f64 / 8000.0;
            if seconds < 6.0 {
                continue;
            }
            let (voice, rest) = (desk.file("voice.wav"), desk.file("rest.wav"));
            let added = self.speech(json!({"do": "tag", "audio": clip}), &["tagging"], 120, false).await?["added"].as_f64().unwrap_or_default();
            self.speech(json!({"do": "separate", "audio": clip, "voice": voice, "rest": rest}), &["separation"], 300, false).await?;
            let (voice, rest) = (ffmpeg::samples(&voice, RATE as u32).await?, ffmpeg::samples(&rest, RATE as u32).await?);
            let compared = tokio::task::spawn_blocking(move || {
                let inner = |sound: &[f32]| sound.get(EDGE..sound.len().saturating_sub(EDGE)).unwrap_or_default().to_vec();
                compare(&inner(&voice), &inner(&rest))
            }).await.map_err(|error| error.to_string())?;
            let at = from + EDGE as f64 / RATE as f64;
            clips.push(Clip {
                at: tenth(at), seconds: tenth(seconds - 1.0), added: (added * 100.0).round() / 100.0,
                music_db: compared.as_ref().map(|(below, _)| tenth(*below)),
                effects: compared.filter(|_| added > 0.0).map(|(_, effects)| effects.iter().map(|effect| tenth(at + effect)).collect()).unwrap_or_default(),
            });
        }
        Ok(summary(&clips))
    }
}

/// Measure the sound of scored videos, the best first.
pub async fn listen(sift: Arc<Sift>) {
    sift.work(1, |sift, busy: Vec<String>| Box::pin(async move {
        if sift.speech_is_needed() {
            return None;
        }
        let now = sift.clock.now();
        sift.report_error("the next sound", sift.store.read(|db| {
            let mut query = db.prepare_cached(
                "SELECT job.subject FROM job JOIN video ON video.id = job.subject WHERE kind = 'sound' AND tries < ?1 AND not_before <= ?2 AND status = 'scored' ORDER BY score DESC LIMIT 5")?;
            let ids = query.query_map((TRIES, now), |row| row.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
            Ok(ids.into_iter().find(|id| !busy.contains(id)))
        })).flatten()
    }), |sift, id| Box::pin(async move {
        let ended = async {
            sift.job_starts("sound", &id)?;
            let result = async {
                let found = sift.lookup(&id, Turn::Background, 0.0).await.map_err(|trouble| match trouble {
                    Trouble::Video(why) => Stop::Failed(why),
                    _ => Stop::Wait,
                })?;
                let report = sift.measure(&found).await?;
                sift.store.write(|db| db.execute("UPDATE reading SET sound = ?2 WHERE video = ?1", (&id, report.to_string())))?;
                Ok(())
            }.await;
            match sift.job_ends("sound", &id, &result)? {
                Ended::Done => {
                    sift.refresh_points()?;
                    sift.tell(What::Videos);
                }
                Ended::Failed(why) => tracing::info!("Sift: the sound of {id} was not measured: {why}"),
                Ended::Later => {}
            }
            Ok::<_, String>(())
        };
        sift.report_error("the sound of a video", ended.await);
        sift.stir();
    })).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frequency: f64, level: f64, seconds: f64) -> Vec<f32> {
        (0..(seconds * RATE as f64) as usize).map(|at| (level * (2.0 * std::f64::consts::PI * frequency * at as f64 / RATE as f64).sin()) as f32).collect()
    }

    #[test]
    fn music_is_measured_against_the_voice() {
        let (below, effects) = compare(&tone(440.0, 0.5, 10.0), &tone(300.0, 0.05, 10.0)).expect("somebody speaks");
        assert!((below - 20.0).abs() < 0.1, "{below}");
        assert!(effects.is_empty(), "{effects:?}");
        assert!(compare(&tone(440.0, 0.0001, 10.0), &tone(300.0, 0.5, 10.0)).is_none(), "nobody speaks");
        assert_eq!((music_level(26.0), music_level(8.0), music_level(17.0)), (0.0, 1.0, 0.5));
    }

    #[test]
    fn a_click_is_an_effect() {
        let mut rest = vec![0.0; 10 * RATE];
        rest[5 * RATE..5 * RATE + 2000].copy_from_slice(&tone(4000.0, 0.4, 1.0)[..2000]);
        let (_, effects) = compare(&tone(440.0, 0.5, 10.0), &rest).expect("somebody speaks");
        assert_eq!(effects.len(), 1, "{effects:?}");
        assert!((effects[0] - 5.0).abs() < 0.05, "{effects:?}");
    }

    #[test]
    fn a_video_without_speech_has_no_points() {
        let clip = Clip { at: 0.5, seconds: 24.0, added: 1.0, music_db: None, effects: Vec::new() };
        assert_eq!(summary(&[clip])["music"], 0);
        let clip = Clip { at: 0.5, seconds: 30.0, added: 1.0, music_db: Some(8.0), effects: vec![1.0; 6] };
        let report = summary(&[clip]);
        assert_eq!((&report["music"], &report["effects"], &report["perMinute"]), (&json!(100.0), &json!(100.0), &json!(12.0)));
    }
}
