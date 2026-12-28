//! The English voice of a foreign video. The voice is separated from the
//! other sounds, and the translated captions are spoken in its place.
//!
//! The sound is made in pieces of five seconds, when the player asks for them,
//! and kept in the cache.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use axum::extract::Path;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Extension;
use bytes::Bytes;
use rusqlite::{params, OptionalExtension};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::ai::Stop;
use super::downloads::SPEECH;
use super::player::Transcript;
use super::routes::{On, Refused};
use super::sources::limiter::Turn;
use super::sources::{Found, Trouble};
use super::{ffmpeg, pages, store, streams, Sift};

pub const RATE: usize = 44_100;
/// The samples in one block of AAC.
const BLOCK: usize = 1024;
/// The blocks of a piece. A short one is made soon after a jump.
const BLOCKS: usize = 216;
/// The samples of a piece.
pub const SEGMENT: usize = BLOCKS * BLOCK;
/// What is separated before and after a piece: the separation garbles the
/// first and last instants.
const AROUND: usize = 40 * BLOCK;
/// How much of the original voice is heard to choose the English one.
const HEARD: usize = 432 * BLOCK;
/// The blocks encoded before a piece, so that it goes on from the last one.
const LEAD: usize = 3;
/// How loud the original voice is made at most, in dB: as loud as the
/// English one.
const SPEECH_LEVEL: f64 = -21.0;
/// How loud the English voice is.
const LOUDNESS: f32 = 0.09;
/// How long the original voice fades, and how much earlier than the English
/// one it is deleted.
const FADE: f64 = RATE as f64 / 5.0;
const EARLY: f64 = RATE as f64 / 4.0;
/// How far from a piece a line can be and still be spoken in it.
const REACH: f64 = 15.0;
/// How long a piece waits for its lines to be translated.
const PATIENCE: Duration = Duration::from_secs(25);
/// How long making one may take.
const LONGEST: Duration = Duration::from_secs(90);
/// How large the cache may be.
const CACHE: u64 = 2_000_000_000;
/// How many spoken passages are kept for the next piece.
const SPOKEN: usize = 6;
/// How long the English voice takes at normal speed, in seconds: for a letter,
/// for a digit besides that, and how much less a whole passage takes. Measured
/// on 90 real passages; half of them differ by at most 4%.
const LETTER: f64 = 0.067;
const DIGIT: f64 = 0.24;
const PASSAGE: f64 = 0.45;
/// The highest speed of the voice.
const FASTEST: f64 = 1.5;
/// How much a spoken passage can be shortened and still sound natural. One
/// that is longer is spoken again.
const SHORTENED: f64 = 1.1;
/// Part of every name in the cache. Another way of making them has another.
const VERSION: &str = "2";

type Spoken = Arc<Vec<f32>>;

#[derive(Default)]
pub struct English {
    /// Locked while a piece is made: the next one uses what this one spoke.
    making: tokio::sync::Mutex<()>,
    init: tokio::sync::OnceCell<Bytes>,
    spoken: Mutex<VecDeque<(String, Spoken)>>,
}

impl English {
    pub fn forget(&self) {
        self.spoken.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}

/// What the English voice says without a break: from `start`, and at most
/// `seconds` long.
#[derive(Clone, Debug, PartialEq)]
struct Passage {
    start: f64,
    seconds: f64,
    text: String,
}

/// Join lines into sentences. A line is (number, start, seconds, English).
fn passages(lines: &[(usize, f64, f64, String)]) -> Vec<Passage> {
    let mut found: Vec<Passage> = Vec::new();
    let mut open: Option<Passage> = None;
    for (at, (n, start, seconds, text)) in lines.iter().enumerate() {
        let end = start + seconds;
        let passage = match open.take() {
            Some(before) => Passage { text: format!("{} {text}", before.text), ..before },
            None => Passage { start: *start, seconds: 0.0, text: text.clone() },
        };
        let next = lines.get(at + 1);
        let gap = next.map_or(99.0, |(_, start, ..)| start - end);
        let length = end - passage.start;
        let sentence = text.trim_end_matches(['"', '\'', ')', ']', '”', '’']).ends_with(['.', '!', '?', '…']) && length > 2.5;
        if gap > 1.2 || next.is_none_or(|(next, ..)| *next != n + 1) || sentence || length > 12.0 {
            let seconds = ((length + gap.clamp(0.0, 3.0)) * 100.0).round() / 100.0;
            found.push(Passage { seconds, ..passage });
        } else {
            open = Some(passage);
        }
    }
    found
}

fn trouble(why: impl Into<String>) -> Trouble {
    Trouble::Video(why.into())
}

fn stopped(stop: Stop) -> Trouble {
    match stop {
        Stop::Failed(why) => trouble(why),
        _ => Trouble::Offline("The speech program is not ready".into()),
    }
}

/// How loud `sound` is where it is not quiet.
fn loudness(sound: &[f32]) -> f32 {
    let (sum, many) = sound.iter().filter(|value| value.abs() > 0.02).fold((0.0, 0), |(sum, many), value| (sum + f64::from(*value).powi(2), many + 1));
    if many == 0 { 0.0 } else { (sum / f64::from(many)).sqrt() as f32 }
}

/// How loud a voice is while it speaks, in dB. `None` when nobody does.
fn level(voice: &[f32]) -> Option<f64> {
    let power: Vec<f64> = voice.chunks_exact(RATE / 100).map(|step| step.iter().map(|value| f64::from(*value).powi(2)).sum::<f64>() / step.len() as f64).collect();
    let least = power.iter().copied().fold(0.0, f64::max) / 100.0;
    let speaking: Vec<f64> = power.into_iter().filter(|power| *power > least).collect();
    let level = 10.0 * (speaking.iter().sum::<f64>() / speaking.len().max(1) as f64 + 1e-10).log10();
    (level > -45.0).then_some((level * 10.0).round() / 10.0)
}

/// The usual pitch of a voice in Hz, 16,000 samples a second.
fn pitch(voice: &[f32]) -> Option<f64> {
    const RATE: usize = 16_000;
    let whole = (voice.iter().map(|value| f64::from(*value).powi(2)).sum::<f64>() / voice.len().max(1) as f64).sqrt();
    let mut found: Vec<f64> = voice.chunks_exact(RATE / 25).filter_map(|window| {
        let mean = window.iter().map(|value| f64::from(*value)).sum::<f64>() / window.len() as f64;
        let window: Vec<f64> = window.iter().map(|value| f64::from(*value) - mean).collect();
        let same = |lag: usize| window.iter().zip(&window[lag..]).map(|(a, b)| a * b).sum::<f64>();
        let power = same(0);
        if (power / window.len() as f64).sqrt() < 0.7 * whole {
            return None;
        }
        let (lag, peak) = (RATE / 350..RATE / 70).map(|lag| (lag, same(lag))).max_by(|a, b| a.1.total_cmp(&b.1))?;
        (peak > 0.5 * power).then_some(RATE as f64 / lag as f64)
    }).collect();
    found.sort_by(f64::total_cmp);
    (found.len() >= 10).then(|| found[found.len() / 2])
}

/// How loud the original voice is at each sample of a window that begins at
/// `from`: silent from just before each passage until its end.
fn kept(passages: &[Passage], from: i64, samples: usize) -> Vec<f32> {
    let mut keep = vec![1.0_f32; samples];
    for passage in passages {
        let begin = passage.start * RATE as f64 - EARLY - from as f64;
        let end = (passage.start + passage.seconds) * RATE as f64 - from as f64;
        let first = (begin - FADE).max(0.0) as usize;
        let last = ((end + FADE).max(0.0) as usize).min(samples);
        for (at, keep) in keep.iter_mut().enumerate().take(last).skip(first) {
            let at = at as f64;
            let outside = (begin - at).max(at - end).max(0.0);
            *keep = keep.min((outside / FADE) as f32);
        }
    }
    keep
}

/// A sound file, for the speech program.
fn wav(samples: &[f32], channels: u16) -> Vec<u8> {
    let bytes = samples.len() as u32 * 2;
    let mut file = Vec::with_capacity(44 + bytes as usize);
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(36 + bytes).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0");
    file.extend_from_slice(&channels.to_le_bytes());
    file.extend_from_slice(&(RATE as u32).to_le_bytes());
    file.extend_from_slice(&(RATE as u32 * 2 * u32::from(channels)).to_le_bytes());
    file.extend_from_slice(&(2 * channels).to_le_bytes());
    file.extend_from_slice(b"\x10\0data");
    file.extend_from_slice(&bytes.to_le_bytes());
    file.extend(samples.iter().flat_map(|value| ((value.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()));
    file
}

/// The blocks in a stream of AAC with a header before each.
fn blocks(mut adts: &[u8]) -> Vec<&[u8]> {
    let mut found = Vec::new();
    while let [0xff, b1, _, b3, b4, b5, ..] = adts {
        let head = if b1 & 1 == 1 { 7 } else { 9 };
        let size = usize::from(b3 & 3) << 11 | usize::from(*b4) << 3 | usize::from(b5 >> 5);
        let Some((block, rest)) = adts.split_at_checked(size).filter(|_| size > head) else { break };
        found.push(&block[head..]);
        adts = rest;
    }
    found
}

/// A piece of an MP4 file: `number` is its place, `blocks` its sound.
fn fragment(number: usize, blocks: &[&[u8]]) -> Vec<u8> {
    let atom = |name: &[u8; 4], content: &[u8]| [&(content.len() as u32 + 8).to_be_bytes()[..], name, content].concat();
    let words = |words: &[u32]| words.iter().flat_map(|word| word.to_be_bytes()).collect::<Vec<u8>>();
    let head = |offset: u32| {
        let track = atom(b"tfhd", &words(&[0x02_0028, 1, BLOCK as u32, 0x0200_0000]));
        let time = atom(b"tfdt", &[words(&[0x0100_0000]), ((number * SEGMENT) as u64).to_be_bytes().to_vec()].concat());
        let sizes: Vec<u32> = blocks.iter().map(|block| block.len() as u32).collect();
        let run = atom(b"trun", &[words(&[0x0000_0201, blocks.len() as u32, offset]), words(&sizes)].concat());
        atom(b"moof", &[atom(b"mfhd", &words(&[0, number as u32 + 1])), atom(b"traf", &[track, time, run].concat())].concat())
    };
    // The sound begins right after the head and the start of its own box.
    let head = head(head(0).len() as u32 + 8);
    [head, atom(b"mdat", &blocks.concat())].concat()
}

/// One part of a video, with everything its English voice depends on.
struct Part {
    id: String,
    /// From 0.
    at: usize,
    start: f64,
    seconds: f64,
}

struct Voice {
    name: String,
    level: f64,
}

impl Part {
    /// `None` when the video has no English voice or no such part.
    fn load(sift: &Sift, id: &str, number: usize) -> Result<Option<Self>, String> {
        let known: Option<(f64, Vec<(f64, f64, String, i64)>)> = sift.store.read(|db| {
            db.query_row("SELECT duration, parts FROM video WHERE id = ?1 AND subtitle_status IS NOT NULL", [id], |row| Ok((row.get(0)?, store::json(row, "parts")?))).optional()
        })?;
        let Some((duration, parts)) = known else { return Ok(None) };
        let at = number.wrapping_sub(1);
        let part = if parts.is_empty() { (at == 0).then_some((0.0, duration)) } else { parts.get(at).map(|part| (part.0, part.1)) };
        Ok(part.map(|(start, seconds)| Self { id: id.into(), at, start, seconds }))
    }

    /// The passages that touch the time from `from` to `to` in this part.
    fn passages(&self, transcript: &Transcript, from: f64, to: f64) -> Vec<Passage> {
        let near = |line: &&(usize, f64, f64, String)| line.1 < to + 2.0 * REACH && line.1 + line.2 > from - 2.0 * REACH;
        let lines: Vec<(usize, f64, f64, String)> = self.lines(transcript).filter_map(|(n, start, seconds)| Some((n, start, seconds, transcript.english.get(&n)?.clone()))).collect();
        let lines: Vec<_> = lines.iter().filter(near).cloned().collect();
        passages(&lines).into_iter().filter(|passage| passage.start < to && passage.start + passage.seconds > from).collect()
    }

    /// The lines with words in this part: (number, start in the part, seconds).
    fn lines<'a>(&'a self, transcript: &'a Transcript) -> impl Iterator<Item = (usize, f64, f64)> + 'a {
        transcript.lines.iter().enumerate().filter(|(_, (start, _, text))| !text.trim().is_empty() && *start >= self.start && *start < self.start + self.seconds.max(1.0))
            .map(|(n, (start, seconds, _))| (n, start - self.start, *seconds))
    }

    /// The transcript, once the lines around the time from `from` to `to` are
    /// translated. The user is there, so they are translated next. While no
    /// account can translate, the original voice is heard at the other lines.
    async fn translated(&self, sift: &Arc<Sift>, from: f64, to: f64) -> Result<Transcript, Trouble> {
        let begun = tokio::time::Instant::now();
        let mut asked = false;
        loop {
            let transcript = sift.transcript(&self.id).map_err(trouble)?.ok_or_else(|| trouble("This video has no transcript"))?;
            let translated = self.lines(&transcript).filter(|(_, start, seconds)| *start < to + REACH && start + seconds > from - REACH).all(|(n, ..)| transcript.english.contains_key(&n));
            let status: Option<String> = sift.store.read(|db| db.query_row("SELECT subtitle_status FROM video WHERE id = ?1", [&self.id], |row| row.get(0))).map_err(trouble)?;
            if translated || matches!(status.as_deref(), Some("done" | "failed")) || !sift.ready(super::settings::Part::Translation, true).await {
                return Ok(transcript);
            }
            if !std::mem::replace(&mut asked, true) {
                sift.translate_opened(&self.id, self.start + from.max(0.0));
            }
            if begun.elapsed() > PATIENCE {
                return Err(trouble("The translation is not ready"));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// The original sound, both channels, from sample `from` on. It is silent
    /// before the start and after the end.
    async fn original(&self, sift: &Sift, from: i64, samples: usize) -> Result<Vec<f32>, Trouble> {
        let (mut newer_than, mut tries) = (0.0, 0);
        loop {
            let found = sift.lookup(&self.id, Turn::Opened, newer_than).await?;
            tries += 1;
            match self.window(sift, &found, from, samples).await {
                Err(Trouble::Refused(_)) if tries < 4 => newer_than = found.looked,
                other => return other,
            }
        }
    }

    async fn window(&self, sift: &Sift, found: &Found, from: i64, samples: usize) -> Result<Vec<f32>, Trouble> {
        let mut window = vec![0.0; samples * 2];
        let track = found.sound(self.at).ok_or_else(|| trouble("This video has no sound"))?;
        let pieces = streams::pieces(sift, found, track).await?.ok_or_else(|| trouble("The sound of this video cannot be read in parts"))?;
        // The first blocks after a jump are not whole.
        let (begin, end) = ((from - 4 * BLOCK as i64) as f64 / RATE as f64, (from + samples as i64) as f64 / RATE as f64);
        let mut wanted = pieces.iter().filter(|piece| piece.end > begin && piece.start < end);
        let Some(first) = wanted.next() else { return Ok(window) };
        let last = wanted.next_back().unwrap_or(first);
        let init = streams::place(sift, found, track).await?.init;
        let (init, sound) = tokio::try_join!(streams::bytes(sift, found, track, 0, init - 1), streams::bytes(sift, found, track, first.first, last.last))?;
        let decoded = ffmpeg::run(&["-flags2", "+skip_manual", "-i", "pipe:0", "-ar", "44100", "-ac", "2", "-f", "f32le", "pipe:1"], Some([init, sound].concat()), 30).await.map_err(trouble)?;
        let decoded = ffmpeg::floats(&decoded);
        let place = (first.start * RATE as f64).round() as i64 - from;
        let (skip, at) = ((-place).max(0) as usize * 2, place.max(0) as usize * 2);
        if let (Some(sound), Some(window)) = (decoded.get(skip..), window.get_mut(at..)) {
            window.iter_mut().zip(sound).for_each(|(window, sound)| *window = *sound);
        }
        Ok(window)
    }

    /// The voice and everything else of a sound with two channels.
    async fn separated(&self, sift: &Sift, sound: &[f32]) -> Result<(Vec<f32>, Vec<f32>), Trouble> {
        let desk = sift.desk().map_err(trouble)?;
        let (audio, voice, rest) = (desk.file("sound.wav"), desk.file("voice.wav"), desk.file("rest.wav"));
        tokio::fs::write(&audio, wav(sound, 2)).await.map_err(|error| trouble(error.to_string()))?;
        sift.speech(json!({"do": "separate", "audio": audio, "voice": voice, "rest": rest}), &["separation"], 60, true).await.map_err(stopped)?;
        let (voice, rest) = tokio::try_join!(ffmpeg::channels(&voice, RATE as u32, 2), ffmpeg::channels(&rest, RATE as u32, 2)).map_err(trouble)?;
        Ok((voice, rest))
    }

    /// The voice that speaks for this video, chosen once for all of it, and
    /// how loud the original one is.
    async fn voice(&self, sift: &Sift) -> Result<Voice, Trouble> {
        let known = || sift.store.read(|db| db.query_row("SELECT name, level FROM voice WHERE video = ?1", [&self.id], |row| Ok(Voice { name: row.get(0)?, level: row.get(1)? })).optional()).map_err(trouble);
        if let Some(voice) = known()? {
            return Ok(voice);
        }
        let _making = sift.english.making.lock().await;
        if let Some(voice) = known()? {
            return Ok(voice);
        }
        let samples = 2 * AROUND + HEARD;
        let mut measured = None;
        // Music or silence at one place says nothing about the voice.
        for place in [0.4, 0.6, 0.2] {
            let from = ((self.seconds * place).round() * RATE as f64) as i64;
            let (voice, _) = self.separated(sift, &self.original(sift, from, samples).await?).await?;
            let mono: Vec<f32> = voice.chunks_exact(2).map(|both| (both[0] + both[1]) / 2.0).skip(AROUND).take(HEARD).collect();
            // Every third sample is close enough to 16,000 a second for a pitch below 350 Hz.
            let slow: Vec<f32> = mono.chunks_exact(3).map(|three| three.iter().sum::<f32>() / 3.0).collect();
            if let Some((level, pitch)) = level(&mono).zip(pitch(&slow).map(|pitch| pitch * RATE as f64 / 48_000.0)) {
                measured = Some((level, pitch));
                break;
            }
        }
        let (level, pitch) = measured.unwrap_or((SPEECH_LEVEL, 0.0));
        let voice = Voice { name: if pitch > 160.0 { "female" } else { "male" }.into(), level };
        sift.store.write(|db| db.execute("INSERT OR REPLACE INTO voice VALUES (?1, ?2, ?3)", params![self.id, voice.name, voice.level])).map_err(trouble)?;
        Ok(voice)
    }
}

/// The speed at which `text` is about `seconds` long.
fn speed(text: &str, seconds: f64) -> f64 {
    let normal = text.chars().count() as f64 * LETTER + text.chars().filter(char::is_ascii_digit).count() as f64 * DIGIT - PASSAGE;
    (normal / seconds).clamp(1.0, FASTEST)
}

/// Speak a passage within its time: a little faster when that is needed.
async fn speak(sift: &Sift, voice: &str, passage: &Passage) -> Result<Spoken, Trouble> {
    let most = passage.seconds.max(0.5);
    let key = format!("{voice}|{most:.1}|{}", passage.text);
    if let Some((_, spoken)) = sift.english.spoken.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|(known, _)| *known == key) {
        return Ok(spoken.clone());
    }
    let desk = sift.desk().map_err(trouble)?;
    let file = desk.file("spoken.wav");
    let say = |speed: f64| {
        let request = json!({"do": "speak", "text": passage.text, "voice": voice, "out": file, "speed": speed});
        async { sift.speech(request, &["voice"], 60, true).await.map(|answer| answer["seconds"].as_f64().unwrap_or_default()).map_err(stopped) }
    };
    // A caption may have no words, such as a row of notes.
    let mut length = 0.0;
    if passage.text.chars().any(char::is_alphanumeric) {
        let first = speed(&passage.text, most);
        length = say(first).await?;
        if length > most * SHORTENED && first < FASTEST {
            length = say((first * length / most * 1.03).min(FASTEST)).await?;
        }
    }
    let mut sound = Vec::new();
    if length > 0.0 {
        let name = format!("file:{}", file.display());
        let tempo = format!("atempo={:.4}", (length / most).clamp(1.0, 2.0));
        sound = ffmpeg::floats(&ffmpeg::run(&["-i", &name, "-af", &tempo, "-ar", "44100", "-ac", "1", "-f", "f32le", "pipe:1"], None, 30).await.map_err(trouble)?);
        sound.truncate((most * RATE as f64) as usize);
        let loud = loudness(&sound);
        if loud > 0.0 {
            sound.iter_mut().for_each(|value| *value = (*value * LOUDNESS / loud).clamp(-0.95, 0.95));
        }
    }
    let sound = Arc::new(sound);
    let mut spoken = sift.english.spoken.lock().unwrap_or_else(PoisonError::into_inner);
    spoken.push_back((key, sound.clone()));
    if spoken.len() > SPOKEN {
        spoken.pop_front();
    }
    Ok(sound)
}

/// The piece `number` of a part, from the cache or made now.
async fn get(sift: &Arc<Sift>, part: &Part, number: usize) -> Result<Bytes, Trouble> {
    let from = (number * SEGMENT) as i64;
    let second = |sample: i64| sample as f64 / RATE as f64;
    let transcript = part.translated(sift, second(from), second(from + SEGMENT as i64)).await?;
    let voice = part.voice(sift).await?;
    // What can be heard in it decides its name, so it is made again when a
    // line of it changes.
    let heard = part.passages(&transcript, second(from - (LEAD * BLOCK) as i64), second(from + SEGMENT as i64));
    let name = format!("{VERSION}|{}|{}|{number}|{}|{}|{heard:?}", part.id, part.at, voice.name, voice.level);
    let file = sift.folder.join("cache").join(&format!("{:x}", Sha256::digest(name.as_bytes()))[..32]);
    if let Some(kept) = from_cache(&file).await {
        return Ok(kept);
    }
    let _making = sift.english.making.lock().await;
    if let Some(kept) = from_cache(&file).await {
        return Ok(kept);
    }
    let (window, samples) = (from - AROUND as i64, 2 * AROUND + SEGMENT);
    let around = part.passages(&transcript, second(window), second(window + samples as i64));
    let louder = 10_f64.powf((SPEECH_LEVEL - voice.level).min(0.0) / 20.0) as f32;
    let background = async {
        let sound = part.original(sift, window, samples).await?;
        if around.is_empty() {
            return Ok(sound);
        }
        let (original, mut rest) = part.separated(sift, &sound).await?;
        let keep = kept(&around, window, samples);
        rest.resize(samples * 2, 0.0);
        rest.iter_mut().zip(original).enumerate().for_each(|(at, (rest, voice))| *rest += voice * keep[at / 2]);
        Ok(rest)
    };
    let english = async {
        let mut spoken = Vec::new();
        for passage in &around {
            spoken.push(speak(sift, &voice.name, passage).await?);
        }
        Ok(spoken)
    };
    // The voice speaks while the original sound loads.
    let (mut mixed, spoken) = tokio::try_join!(background, english)?;
    mixed.iter_mut().for_each(|value| *value *= louder);
    for (passage, spoken) in around.iter().zip(spoken) {
        let place = (passage.start * RATE as f64) as i64 - window;
        for (at, value) in spoken.iter().enumerate() {
            let at = place + at as i64;
            if (0..samples as i64).contains(&at) {
                mixed[at as usize * 2] += value;
                mixed[at as usize * 2 + 1] += value;
            }
        }
    }
    // The encoder begins with a block of silence.
    let sound: Vec<u8> = mixed[(AROUND - (LEAD - 1) * BLOCK) * 2..(samples - AROUND + BLOCK) * 2].iter().flat_map(|value| value.clamp(-0.98, 0.98).to_le_bytes()).collect();
    let encoded = ffmpeg::run(&["-f", "f32le", "-ar", "44100", "-ac", "2", "-i", "pipe:0", "-c:a", "aac", "-b:a", "160000", "-f", "adts", "pipe:1"], Some(sound), 30).await.map_err(trouble)?;
    let blocks = blocks(&encoded);
    let blocks = blocks.get(LEAD..LEAD + BLOCKS).ok_or_else(|| trouble("The sound could not be encoded"))?;
    let made = fragment(number, blocks);
    to_cache(sift, file, made.clone()).await.map_err(trouble)?;
    Ok(made.into())
}

async fn from_cache(file: &std::path::Path) -> Option<Bytes> {
    let bytes = tokio::fs::read(file).await.ok()?;
    // What is still used is removed last.
    let file = file.to_path_buf();
    let _ = tokio::task::spawn_blocking(move || std::fs::File::options().write(true).open(file).and_then(|file| file.set_modified(SystemTime::now()))).await;
    Some(bytes.into())
}

async fn to_cache(sift: &Sift, file: PathBuf, bytes: Vec<u8>) -> Result<(), String> {
    let folder = sift.folder.join("cache");
    tokio::task::spawn_blocking(move || {
        let failed = |error: std::io::Error| format!("The cache could not be written: {error}");
        std::fs::create_dir_all(&folder).map_err(failed)?;
        let part = file.with_extension("part");
        std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, &file)).map_err(failed)?;
        shrink(&folder).map_err(failed)
    }).await.map_err(|error| error.to_string())?
}

/// Remove the files used longest ago until the rest is below the limit.
fn shrink(folder: &std::path::Path) -> std::io::Result<()> {
    let mut files: Vec<(SystemTime, u64, PathBuf)> = std::fs::read_dir(folder)?.flatten()
        .filter_map(|entry| Some((entry.metadata().ok().filter(std::fs::Metadata::is_file)?, entry.path())))
        .filter_map(|(about, path)| Some((about.modified().ok()?, about.len(), path))).collect();
    let mut whole: u64 = files.iter().map(|file| file.1).sum();
    files.sort();
    for (_, bytes, path) in files {
        if whole <= CACHE {
            break;
        }
        std::fs::remove_file(path)?;
        whole -= bytes;
    }
    Ok(())
}

/// What starts the decoder: the same for every video.
async fn init(sift: &Sift) -> Result<Bytes, Trouble> {
    sift.english.init.get_or_try_init(|| async {
        let silence = vec![0; RATE / 5 * 8];
        let args = ["-f", "f32le", "-ar", "44100", "-ac", "2", "-i", "pipe:0", "-c:a", "aac", "-b:a", "160000", "-f", "mp4", "-use_editlist", "0", "-movflags", "empty_moov+default_base_moof+frag_keyframe", "pipe:1"];
        let file = ffmpeg::run(&args, Some(silence), 30).await.map_err(trouble)?;
        let end = file.windows(4).position(|name| name == b"moof").and_then(|at| at.checked_sub(4)).ok_or_else(|| trouble("The sound could not be encoded"))?;
        Ok(Bytes::copy_from_slice(&file[..end]))
    }).await.cloned()
}

/// Make the first piece before the player asks for it.
pub async fn begin(sift: &Arc<Sift>, id: &str, at: f64) {
    let part = (1..).map_while(|number| Part::load(sift, id, number).ok().flatten()).find(|part| at < part.start + part.seconds);
    let Some(part) = part else { return };
    let number = ((at - part.start).max(0.0) * RATE as f64) as usize / SEGMENT;
    if let Err(why) = get(sift, &part, number).await {
        tracing::info!("Sift: the English voice of {id} did not begin: {}", why.text());
    }
}

pub async fn piece(Extension(sift): On, Path((id, number, name)): Path<(String, usize, String)>) -> Result<Response, Refused> {
    pages::valid(&id)?;
    let part = Part::load(&sift, &id, number)?.ok_or_else(|| Refused::missing("This sound"))?;
    let bytes = if name == "init" {
        init(&sift).await?
    } else {
        let number: usize = name.parse().map_err(|_| Refused::missing("This sound"))?;
        if number as f64 * SEGMENT as f64 / RATE as f64 >= part.seconds.max(1.0) + 1.0 {
            return Err(Refused::missing("This sound"));
        }
        if !sift.downloads.has(&[SPEECH, "voice", "separation"]) {
            return Err(Trouble::Offline("The speech program is not installed yet".into()).into());
        }
        tokio::time::timeout(LONGEST, get(&sift, &part, number)).await.unwrap_or_else(|_| Err(trouble("The English voice took too long")))?
    };
    Ok(([(header::CONTENT_TYPE, "audio/mp4"), (header::CACHE_CONTROL, "no-store")], bytes).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(lines: &[(usize, f64, f64, &str)]) -> Vec<(usize, f64, f64, String)> {
        lines.iter().map(|(n, start, seconds, text)| (*n, *start, *seconds, text.to_string())).collect()
    }

    #[test]
    fn a_passage_is_spoken_as_fast_as_its_time_needs() {
        let text = "This line has so many words that nobody could say all of them at a normal speed in only four seconds.";
        assert_eq!(speed(text, 10.0), 1.0);
        assert!((speed(text, 5.0) - 1.26).abs() < 0.02, "{}", speed(text, 5.0));
        assert_eq!(speed(text, 2.0), FASTEST);
        assert!(speed("In 1998 it was 1500", 1.5) > speed("In that year it was", 1.5));
    }

    #[test]
    fn lines_are_joined_into_sentences() {
        let found = passages(&lines(&[(0, 0.0, 2.0, "The market opens"), (1, 2.0, 2.0, "at six."), (2, 4.5, 2.0, "Nobody"), (3, 8.0, 1.0, "waits"), (5, 9.0, 1.0, "long")]));
        let found: Vec<(f64, f64, &str)> = found.iter().map(|one| (one.start, one.seconds, one.text.as_str())).collect();
        assert_eq!(found, [(0.0, 4.5, "The market opens at six."), (4.5, 3.5, "Nobody"), (8.0, 1.0, "waits"), (9.0, 4.0, "long")]);
    }

    #[test]
    fn the_original_voice_is_silent_during_a_passage() {
        let keep = kept(&[Passage { start: 2.0, seconds: 1.0, text: String::new() }], 0, 4 * RATE);
        let at = |second: f64| keep[(second * RATE as f64) as usize];
        assert_eq!([at(1.0), at(1.76), at(2.5), at(2.99), at(3.3)], [1.0, 0.0, 0.0, 0.0, 1.0]);
        assert!((at(1.65) - 0.5).abs() < 0.01 && (at(3.1) - 0.5).abs() < 0.01);
    }

    #[test]
    fn the_pitch_of_a_voice_is_found() {
        let tone = |hertz: f64| -> Vec<f32> { (0..32_000).map(|at| (0.2 * (std::f64::consts::TAU * hertz * f64::from(at) / 16_000.0).sin()) as f32).collect() };
        assert!((pitch(&tone(110.0)).expect("a voice") - 110.0).abs() < 2.0);
        assert!((pitch(&tone(220.0)).expect("a voice") - 220.0).abs() < 4.0);
        assert_eq!(pitch(&[0.0; 32_000]), None);
        assert_eq!(level(&[0.0; 44_100]), None);
    }
}
