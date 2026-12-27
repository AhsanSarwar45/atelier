//! Speaks text, separates the voice from other sound, and tells whether music or effects were added.
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::Deserialize;
use sherpa_onnx::{
    AudioTagging, AudioTaggingConfig, AudioTaggingModelConfig, GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsModelConfig,
    OfflineTtsSupertonicModelConfig,
};

use crate::audio::{self, Recording};
use crate::models::{loaded, Folder, THREADS};
use crate::separation::{self, Separator};
use crate::Result;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Voice {
    Female = 0,
    Male = 5,
}

#[derive(Default)]
pub struct Speaker(Option<OfflineTts>);

impl Speaker {
    /// Writes the spoken text to `out` and returns its length in seconds.
    pub fn speak(&mut self, folder: &Folder, text: &str, voice: Voice, speed: f32, out: &Path) -> Result<f64> {
        if !text.chars().any(char::is_alphanumeric) {
            return Err("There are no words to speak".into());
        }
        if !(0.5..=2.0).contains(&speed) {
            return Err("The speed must be between 0.5 and 2".into());
        }
        let model = loaded(&mut self.0, || supertonic(folder))?;
        let config = GenerationConfig {
            sid: voice as i32,
            speed,
            num_steps: 5,
            extra: Some(HashMap::from([("lang".into(), "en".into())])),
            ..Default::default()
        };
        let spoken = model.generate_with_config(&text.replace('\0', " "), &config, None::<fn(&[f32], f32) -> bool>);
        let spoken = spoken.ok_or("The text could not be spoken")?;
        let rate = u32::try_from(spoken.sample_rate()).map_err(|_| "The text could not be spoken")?;
        let samples = trim(spoken.samples(), rate as usize);
        if samples.is_empty() {
            return Err("The text could not be spoken".into());
        }
        audio::write(out, rate, &[samples])?;
        Ok(samples.len() as f64 / f64::from(rate))
    }
}

/// Without the silence before and after the words.
fn trim(samples: &[f32], rate: usize) -> &[f32] {
    let loud = |sample: &f32| sample.abs() > 0.01;
    match (samples.iter().position(loud), samples.iter().rposition(loud)) {
        (Some(first), Some(last)) => &samples[first.saturating_sub(rate / 50)..(last + rate / 20).min(samples.len())],
        _ => samples,
    }
}

fn supertonic(folder: &Folder) -> Result<OfflineTts> {
    let file = |name: &str| folder.file(&format!("voice/{name}")).map(Some);
    let supertonic = OfflineTtsSupertonicModelConfig {
        duration_predictor: file("duration_predictor.int8.onnx")?,
        text_encoder: file("text_encoder.int8.onnx")?,
        vector_estimator: file("vector_estimator.int8.onnx")?,
        vocoder: file("vocoder.int8.onnx")?,
        tts_json: file("tts.json")?,
        unicode_indexer: file("unicode_indexer.bin")?,
        voice_style: file("voice.bin")?,
    };
    let model = OfflineTtsModelConfig { supertonic, num_threads: THREADS, ..Default::default() };
    OfflineTts::create(&OfflineTtsConfig { model, ..Default::default() }).ok_or_else(|| "The voice model could not be loaded".into())
}

#[derive(Default)]
pub struct Splitter(Option<Separator>);

/// The library needs 6 MB for each second, and all models together must stay below 3 GB.
const LONGEST_SEPARATION: usize = 120;

impl Splitter {
    /// Writes the voice and all other sound as two files, both exactly as long as the recording.
    pub fn separate(&mut self, folder: &Folder, audio: &Path, voice: &Path, rest: &Path) -> Result<()> {
        let most = LONGEST_SEPARATION * separation::RATE as usize * 2;
        let samples = Recording::open(audio, separation::RATE, 2)?.next(most + 1)?;
        if samples.is_empty() {
            return Err("The recording is empty".into());
        }
        if samples.len() > most {
            return Err(format!("At most {LONGEST_SEPARATION} seconds can be separated at once"));
        }
        let sound = [0, 1].map(|channel| samples.iter().skip(channel).step_by(2).copied().collect());
        drop(samples);
        let separator = loaded(&mut self.0, || {
            let [vocals, other] = ["vocals", "accompaniment"].map(|part| folder.file(&format!("separation/{part}.fp16.onnx")));
            Separator::new(&vocals?, &other?, THREADS).ok_or_else(|| "The separation model could not be loaded".into())
        })?;
        let parts = separator.split(sound).ok_or("The voice could not be separated")?;
        for (path, [left, right]) in [voice, rest].into_iter().zip(&parts) {
            audio::write(path, separation::RATE, &[left, right])?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Tagger(Option<AudioTagging>);

/// The model's names for added sound.
const ADDED: [&str; 6] = ["Music", "Whoosh, swoosh, swish", "Sound effect", "Ding", "Boing", "Zing"];
const TAG_RATE: usize = 16_000;
/// The model takes up to 10 seconds at once.
const WINDOW: usize = 10 * TAG_RATE;

impl Tagger {
    /// How likely it is that music or effects were added, from 0 to 1.
    pub fn added(&mut self, folder: &Folder, audio: &Path) -> Result<f64> {
        let model = loaded(&mut self.0, || ced(folder))?;
        let mut recording = Recording::open(audio, TAG_RATE as u32, 1)?;
        let mut best: BTreeMap<String, f32> = BTreeMap::new();
        let mut samples = recording.next(WINDOW)?;
        if samples.is_empty() {
            return Err("The recording is empty".into());
        }
        // The library ends the process when it gets only a few hundredths of a second.
        samples.resize(samples.len().max(TAG_RATE), 0.0);
        loop {
            let stream = model.create_stream();
            stream.accept_waveform(TAG_RATE as i32, &samples);
            for event in model.compute(&stream, 60) {
                if ADDED.contains(&event.name.as_str()) {
                    let probability = best.entry(event.name).or_default();
                    *probability = probability.max(event.prob);
                }
            }
            // A short rest at the end says too little.
            samples = recording.next(WINDOW)?;
            if samples.len() <= WINDOW / 2 {
                break;
            }
        }
        // Lectures stay below 0.04, and videos with music in the background start at about 0.24.
        Ok(((f64::from(best.values().sum::<f32>()) - 0.05) / 0.17).clamp(0.0, 1.0))
    }
}

fn ced(folder: &Folder) -> Result<AudioTagging> {
    let model = AudioTaggingModelConfig { ced: Some(folder.file("tagging/model.int8.onnx")?), num_threads: THREADS, ..Default::default() };
    let config = AudioTaggingConfig { model, labels: Some(folder.file("tagging/class_labels_indices.csv")?), top_k: 60 };
    AudioTagging::create(&config).ok_or_else(|| "The tagging model could not be loaded".into())
}
