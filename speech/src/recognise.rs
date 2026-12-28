//! Finds speech in a recording and writes it down as subtitle lines.
use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;
use sherpa_onnx::{
    OfflineRecognizer, OfflineRecognizerConfig, OfflineSenseVoiceModelConfig, OfflineTransducerModelConfig, SileroVadModelConfig,
    VadModelConfig, VoiceActivityDetector,
};

use crate::audio::Recording;
use crate::models::{loaded, Folder, Settings, THREADS};
use crate::Result;

const RATE: usize = 16_000;
/// What the detector takes at once.
const CHUNK: usize = 512;
/// The detector drops the first sounds of a sentence, so the models also hear a little of the
/// recording before the speech, but nothing of the speech before that, and a little after it.
/// SenseVoice needs more of the silence before a sentence than Parakeet to read it well.
const BEFORE: usize = RATE;
const BEFORE_ENGLISH: usize = RATE / 5;
const AFTER: usize = RATE / 5;
/// How much of a silent stretch is kept. It includes the third of a second that the detector needs.
const KEPT: usize = 2 * RATE;
/// A longer stretch of speech is cut into several lines.
const LINE_SECONDS: f32 = 6.0;
const LINE_TOKENS: usize = 26;

#[derive(Serialize)]
pub struct Line {
    start: f64,
    end: f64,
    text: String,
}

/// What was said in a stretch of speech. `times` are the seconds at which the tokens start.
struct Heard {
    text: String,
    tokens: Vec<String>,
    times: Vec<f32>,
    language: String,
}

#[derive(Default)]
pub struct Recogniser {
    /// SenseVoice: Chinese, Japanese and Korean, and what language it is.
    asian: Option<OfflineRecognizer>,
    /// Parakeet, because SenseVoice drops letters in English.
    english: Option<OfflineRecognizer>,
}

impl Recogniser {
    /// The language that was spoken, and the lines. No language when there are no words.
    pub fn recognise(&mut self, folder: &Folder, audio: &Path, language: Option<&str>) -> Result<(Option<&'static str>, Vec<Line>)> {
        let mut lines: Vec<Line> = vec![];
        let mut votes = BTreeMap::new();
        speech(folder, audio, |stretch| {
            let heard = self.hear(folder, &stretch, language == Some("en"))?;
            if heard.text.trim().is_empty() {
                return Ok(());
            }
            *votes.entry(heard.language).or_default() += stretch.end - stretch.start;
            let (offset, length) = (stretch.from as f64 / RATE as f64, (stretch.end - stretch.from) as f32 / RATE as f32);
            let cut = if heard.tokens.is_empty() || heard.tokens.len() != heard.times.len() {
                vec![((stretch.start - stretch.from) as f32 / RATE as f32, length, heard.text.trim().to_owned())]
            } else {
                split_line(&heard.tokens, &heard.times, length)
            };
            for (from, to, text) in cut.into_iter().filter(|(_, _, text)| !text.is_empty()) {
                let start = hundredths(offset + f64::from(from)).max(lines.last().map_or(0.0, |line| line.end));
                lines.push(Line { start, end: hundredths(offset + f64::from(to)).max(start), text });
            }
            Ok(())
        })?;
        Ok((spoken_language(lines.iter().flat_map(|line| line.text.chars()), &votes), lines))
    }

    fn hear(&mut self, folder: &Folder, stretch: &Stretch, english: bool) -> Result<Heard> {
        let heard = run(loaded(&mut self.asian, || sense_voice(folder))?, stretch.samples)?;
        // A stray Chinese character does not make a line of an English recording Chinese.
        let asian = if english { asian_share(heard.text.chars()).is_some_and(|share| share > 0.3) } else { heard.text.chars().any(is_asian) };
        if heard.text.trim().is_empty() || asian || stretch.end - stretch.start < RATE / 5 {
            return Ok(heard);
        }
        let skipped = (stretch.start - stretch.from).saturating_sub(BEFORE_ENGLISH);
        let mut heard = run(loaded(&mut self.english, || parakeet(folder))?, &stretch.samples[skipped..])?;
        heard.times.iter_mut().for_each(|time| *time += skipped as f32 / RATE as f32);
        Ok(Heard { language: "en".into(), ..heard })
    }
}

/// The stretches of speech in a recording, in seconds.
pub fn detect(folder: &Folder, audio: &Path) -> Result<Vec<[f64; 2]>> {
    let mut spans = vec![];
    speech(folder, audio, |stretch| {
        spans.push([stretch.start, stretch.end].map(|at| hundredths(at as f64 / RATE as f64)));
        Ok(())
    })?;
    Ok(spans)
}

/// Speech from sample `start` to `end` of a recording. `samples` begin at `from` and have a margin on both sides.
struct Stretch<'a> {
    start: usize,
    end: usize,
    from: usize,
    samples: &'a [f32],
}

/// Calls `each` with every stretch of speech, one after the other.
fn speech(folder: &Folder, audio: &Path, mut each: impl FnMut(Stretch) -> Result<()>) -> Result<()> {
    let config = VadModelConfig {
        silero_vad: SileroVadModelConfig {
            model: Some(folder.file("recognition/silero_vad.onnx")?),
            min_silence_duration: 0.25,
            max_speech_duration: 7.0, // keeps each subtitle readable
            ..Default::default()
        },
        sample_rate: RATE as i32,
        ..Default::default()
    };
    let detector = VoiceActivityDetector::create(&config, 60.0).ok_or("The speech detector could not be loaded")?;
    let mut recording = Recording::open(audio, RATE as u32, 1)?;
    // The last part of the recording, from sample `first` on, and where the last stretch ended.
    let (mut held, mut first, mut before) = (vec![], 0, 0);
    loop {
        let samples = recording.next(CHUNK)?;
        let ended = samples.len() < CHUNK;
        held.extend_from_slice(&samples);
        if ended {
            detector.flush();
        } else {
            detector.accept_waveform(&samples);
        }
        while let Some(segment) = detector.front() {
            let end = segment.start().max(0) as usize + segment.samples().len();
            let earliest = before.max(first);
            let start = (segment.start().max(0) as usize).clamp(earliest, end.max(earliest));
            let from = start.saturating_sub(BEFORE).max(earliest);
            let to = (end + AFTER).min(first + held.len()).max(from);
            each(Stretch { start, end, from, samples: &held[from - first..to - first] })?;
            before = end.max(start);
            detector.pop();
        }
        if ended {
            return Ok(());
        }
        // Not for every chunk, because the rest has to be moved.
        if !detector.detected() && held.len() > 10 * KEPT {
            first += held.len() - KEPT;
            held.drain(..held.len() - KEPT);
        }
    }
}

fn sense_voice(folder: &Folder) -> Result<OfflineRecognizer> {
    let mut config = OfflineRecognizerConfig::default();
    config.model_config.sense_voice =
        OfflineSenseVoiceModelConfig { model: Some(folder.file("recognition/model.int8.onnx")?), use_itn: true, ..Default::default() };
    config.model_config.tokens = Some(folder.file("recognition/tokens.txt")?);
    config.model_config.num_threads = THREADS;
    OfflineRecognizer::create(&config).ok_or_else(|| "The speech recognition model could not be loaded".into())
}

fn parakeet(folder: &Folder) -> Result<OfflineRecognizer> {
    // Without this, onnxruntime keeps a second copy of the weights in memory.
    let settings = Settings::new("SessionConfig.session.disable_prepacking=1\n")?;
    let mut config = OfflineRecognizerConfig::default();
    config.model_config.transducer = OfflineTransducerModelConfig {
        encoder: Some(folder.file("english/encoder.int8.onnx")?),
        decoder: Some(folder.file("english/decoder.int8.onnx")?),
        joiner: Some(folder.file("english/joiner.int8.onnx")?),
    };
    config.model_config.tokens = Some(folder.file("english/tokens.txt")?);
    config.model_config.model_type = Some("nemo_transducer".into());
    config.model_config.num_threads = THREADS;
    config.model_config.provider = Some(settings.provider());
    OfflineRecognizer::create(&config).ok_or_else(|| "The English speech recognition model could not be loaded".into())
}

fn run(model: &OfflineRecognizer, samples: &[f32]) -> Result<Heard> {
    let stream = model.create_stream();
    stream.accept_waveform(RATE as i32, samples);
    model.decode(&stream);
    let heard = stream.get_result().ok_or("The speech recognition gave no result")?;
    // Accented Mandarin is often taken for Cantonese. Both are written Chinese here.
    let language = match heard.lang.trim_matches(['<', '|', '>']) {
        "yue" => "zh".into(),
        language => language.to_owned(),
    };
    Ok(Heard { text: heard.text, tokens: heard.tokens, times: heard.timestamps.unwrap_or_default(), language })
}

/// Cuts a long stretch of speech into lines (start, end, text) at its longest pauses.
fn split_line(tokens: &[String], times: &[f32], end: f32) -> Vec<(f32, f32, String)> {
    let count = tokens.len();
    if count < 8 || (end - times[0] <= LINE_SECONDS && count <= LINE_TOKENS) {
        return vec![(times[0], end, tokens.concat().replace('▁', " ").trim().to_owned())];
    }
    let middle = (count / 4).max(2)..(count * 3 / 4).max(3);
    // "▁" or a space marks the start of a word in languages with spaces. Never cut inside a word.
    let mut starts: Vec<usize> = middle.clone().filter(|&at| tokens[at].starts_with(|first| first == '▁' || first == ' ' || is_asian(first))).collect();
    if starts.is_empty() {
        starts = middle.collect();
    }
    let pause = |at: usize| times[at] - times[at - 1];
    let cut = starts.into_iter().reduce(|best, at| if pause(at) > pause(best) { at } else { best }).unwrap_or(count / 2);
    let mut lines = split_line(&tokens[..cut], &times[..cut], times[cut]);
    lines.extend(split_line(&tokens[cut..], &times[cut..], end));
    lines
}

/// The model also guesses a language for music and noise, so the recognised text has the last word.
fn spoken_language(text: impl Iterator<Item = char>, votes: &BTreeMap<String, usize>) -> Option<&'static str> {
    let asian = asian_share(text)? > 0.3;
    let possible: &[&'static str] = if asian { &["zh", "ja", "ko"] } else { &["en"] };
    Some(possible.iter().copied().max_by_key(|one| (votes.get(*one), *one == "zh")).unwrap_or("en"))
}

/// How many of the letters are Chinese, Japanese or Korean, or None without letters.
fn asian_share(text: impl Iterator<Item = char>) -> Option<f64> {
    let (mut asian, mut letters) = (0, 0);
    for one in text.filter(|one| one.is_alphabetic()) {
        letters += 1;
        asian += usize::from(is_asian(one));
    }
    (letters > 0).then(|| asian as f64 / letters as f64)
}

fn is_asian(one: char) -> bool {
    one > '\u{2E80}'
}

fn hundredths(seconds: f64) -> f64 {
    (seconds * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// given: tokens with their pauses, and what the old app made of them
    /// when: they are split
    /// then: the lines are the same: cut at the longest pause, but not inside a word that could stay whole
    #[test]
    fn long_speech_is_cut_where_the_old_app_cut_it() {
        let english: Vec<&str> = "▁The ▁pr ice ▁of ▁bre ad ▁rose ▁in ▁the ▁sp r ing".split(' ').collect();
        let chinese: Vec<String> = "开饭时间早上九点至下午五点大家一起吃饭不要迟到谢谢大家合作了".chars().map(String::from).collect();
        let chinese: Vec<&str> = chinese.iter().map(String::as_str).collect();
        let one_word: Vec<&str> = "▁a b b b b b b b b b b b".split(' ').collect();
        let pauses = |usual: f32, longer: &[(usize, f32)], count: usize| -> Vec<f32> {
            let pause = |at| longer.iter().find(|one| one.0 == at).map_or(if at == 0 { 0.4 } else { usual }, |one| one.1);
            (0..count).scan(0.0, |time, at| Some({ *time += pause(at); *time })).collect()
        };
        for (tokens, times, end, wanted) in [
            (&english, pauses(0.3, &[(5, 1.5), (6, 1.2)], 12), 8.0, vec![(0.4, 4.3, "The price of bread"), (4.3, 8.0, "rose in the spring")]),
            (&english, pauses(0.3, &[], 12), 5.0, vec![(0.4, 5.0, "The price of bread rose in the spring")]),
            (&chinese, pauses(0.2, &[(10, 0.5)], 30), 6.4, vec![(0.4, 2.7, "开饭时间早上九点至下"), (2.7, 6.4, "午五点大家一起吃饭不要迟到谢谢大家合作了")]),
            (&one_word, pauses(0.3, &[(5, 1.0)], 12), 8.0, vec![(0.4, 2.6, "abbbb"), (2.6, 8.0, "bbbbbbb")]),
        ] {
            let tokens: Vec<String> = tokens.iter().map(|&token| token.to_owned()).collect();
            let lines = split_line(&tokens, &times, end);
            let rounded: Vec<_> = lines.iter().map(|(from, to, text)| (hundredths(f64::from(*from)), hundredths(f64::from(*to)), text.as_str())).collect();
            assert_eq!(rounded, wanted);
        }
    }
}
