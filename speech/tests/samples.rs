//! The speech program with its real models: scripts/speech-test.sh NAME
//!
//! It reads one JSON request per line and writes one JSON answer per line.
//! `samples/mixed.flac` was made for these tests: a synthetic voice over
//! synthetic chords. `samples/mixed.json` holds what the old Sift app measures
//! in it. The Chinese, Japanese and Korean recordings are the official samples
//! of the speech model and are downloaded with it.
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{json, Value};

struct Program {
    child: Child,
    requests: ChildStdin,
    answers: BufReader<ChildStdout>,
}

impl Program {
    /// Starts it, optionally below a memory limit like the one Atelier sets.
    fn start(limit: Option<&str>) -> Self {
        let mut command = match limit {
            Some(limit) => {
                let mut command = Command::new("systemd-run");
                command.args(["--user", "--scope", "--collect", "--quiet", "-p", &format!("MemoryMax={limit}"), "-p", "MemorySwapMax=0", "--"]);
                command.arg(env!("CARGO_BIN_EXE_atelier-speech"));
                command
            }
            None => Command::new(env!("CARGO_BIN_EXE_atelier-speech")),
        };
        let mut child = command.arg("--models").arg(models()).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (requests, answers) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        Self { child, requests, answers }
    }

    fn ask(&mut self, request: Value) -> Value {
        let mut given = json!({"id": 7});
        given.as_object_mut().unwrap().extend(request.as_object().unwrap().clone());
        writeln!(self.requests, "{given}").unwrap();
        let mut answer = String::new();
        self.answers.read_line(&mut answer).unwrap();
        assert!(!answer.is_empty(), "the program ended: {:?}", self.child.wait());
        let answer: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(answer["id"], 7, "{answer}");
        assert!(answer["error"].is_null(), "{answer}");
        answer
    }

    fn text(&mut self, audio: &Path) -> (String, String) {
        let answer = self.ask(json!({"do": "recognise", "audio": audio}));
        let lines = answer["lines"].as_array().unwrap();
        for pair in lines.windows(2) {
            assert!(pair[0]["end"].as_f64() <= pair[1]["start"].as_f64().map(|start| start + 0.01), "lines overlap: {pair:?}");
        }
        let text: Vec<_> = lines.iter().map(|line| line["text"].as_str().unwrap().trim()).collect();
        (answer["language"].as_str().unwrap().into(), text.join(" "))
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn models() -> PathBuf {
    std::env::var_os("ATELIER_SPEECH_MODELS").expect("run scripts/speech-test.sh").into()
}

fn official(name: &str) -> PathBuf {
    models().join("samples").join(format!("{name}.wav"))
}

fn ffmpeg(arguments: &[&str]) {
    assert!(Command::new("ffmpeg").args(["-v", "error", "-y"]).args(arguments).status().unwrap().success());
}

/// The recording made for these tests, as WAV, and what the old app measures in it.
fn mixed(folder: &Path) -> (PathBuf, Value) {
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/samples");
    let wav = folder.join("mixed.wav");
    ffmpeg(&["-i", own.join("mixed.flac").to_str().unwrap(), wav.to_str().unwrap()]);
    (wav, serde_json::from_str(&std::fs::read_to_string(own.join("mixed.json")).unwrap()).unwrap())
}

/// Letters only, so that punctuation and case do not count.
fn letters(text: &str) -> String {
    text.chars().filter(|one| one.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// given: the official Chinese, Japanese and Korean recordings
/// when: each is recognised without naming its language
/// then: each has the right language and the published text
#[test]
fn chinese_japanese_and_korean_are_recognised() {
    let mut program = Program::start(None);
    for (name, wanted) in [
        ("zh", "开饭时间早上9点至下午5点。"),
        ("ja", "うちの中学は弁当制で持っていきない場合は50円の学校販売のパンを買う。"),
        ("ko", "조금만 생각을 하면서 살면 훨씬 편할 거야."),
    ] {
        let (language, text) = program.text(&official(name));
        assert_eq!((language.as_str(), letters(&text)), (name, letters(wanted)), "{name}: {text}");
    }
}

/// given: an English sentence
/// when: both voices speak it and the program recognises the result
/// then: the language is English and the words are the same
#[test]
fn spoken_english_is_recognised_as_written() {
    let folder = tempfile::tempdir().unwrap();
    let sentence = "The price of bread rose in the spring, and nobody in the village could say why.";
    let mut program = Program::start(None);
    for voice in ["male", "female"] {
        let out = folder.path().join(format!("{voice}.wav"));
        let made = program.ask(json!({"do": "speak", "text": sentence, "voice": voice, "out": out}));
        assert!((3.0..9.0).contains(&made["seconds"].as_f64().unwrap()), "{made}");
        let (language, text) = program.text(&out);
        assert_eq!((language.as_str(), letters(&text)), ("en", letters(sentence)), "{voice}: {text}");
    }
}

/// given: a recording with quiet music under a voice
/// when: the program says how likely added sound is
/// then: the value is within 0.02 of the old app's
#[test]
fn tagging_gives_the_old_apps_value() {
    let folder = tempfile::tempdir().unwrap();
    let (audio, old) = mixed(folder.path());
    let added = Program::start(None).ask(json!({"do": "tag", "audio": audio}))["added"].as_f64().unwrap();
    println!("added {added}, old app {}", old["added"]);
    assert!((added - old["added"].as_f64().unwrap()).abs() <= 0.02);
}

/// given: the same recording
/// when: the voice is separated from the other sound
/// then: without the first and last half second, each part has the old app's level in every tenth of a second, with less than 1% difference overall
#[test]
fn separation_gives_the_old_apps_sound() {
    let folder = tempfile::tempdir().unwrap();
    let (audio, old) = mixed(folder.path());
    let [voice, rest] = ["voice", "rest"].map(|name| folder.path().join(format!("{name}.wav")));
    Program::start(None).ask(json!({"do": "separate", "audio": audio, "voice": voice, "rest": rest}));
    for (name, path) in [("voice", &voice), ("rest", &rest)] {
        let raw = folder.path().join("raw");
        ffmpeg(&["-i", path.to_str().unwrap(), "-ar", "44100", "-ac", "2", "-f", "f32le", raw.to_str().unwrap()]);
        let samples: Vec<f32> = std::fs::read(&raw).unwrap().chunks_exact(4).map(|four| f32::from_le_bytes(four.try_into().unwrap())).collect();
        let (edge, block) = (44_100 / 2 * 2, 44_100 / 10 * 2);
        let heard: Vec<f64> = samples[edge..samples.len() - edge].chunks_exact(block)
            .map(|part| (part.iter().map(|one| f64::from(*one).powi(2)).sum::<f64>() / part.len() as f64).sqrt()).collect();
        let wanted: Vec<f64> = old[name].as_array().unwrap().iter().map(|one| one.as_f64().unwrap()).collect();
        assert_eq!(heard.len(), wanted.len(), "{name}: its length changed");
        let apart: f64 = heard.iter().zip(&wanted).map(|(a, b)| (a - b).abs()).sum::<f64>() / wanted.iter().sum::<f64>();
        println!("{name}: {:.3}% apart", apart * 100.0);
        assert!(apart < 0.01);
    }
}

/// given: a recording of 3.5 hours, half of it speech
/// when: it is recognised with 3 GB of memory and no swap
/// then: it finishes, with the last sentence at the end of the recording
#[test]
fn a_recording_of_3_5_hours_needs_less_than_3_gb() {
    let folder = tempfile::tempdir().unwrap();
    let audio = folder.path().join("long.wav");
    // One round is the sample and as much silence.
    let seconds = 12_600;
    ffmpeg(&["-stream_loop", "-1", "-i", official("zh").to_str().unwrap(), "-af", "volume='if(lt(mod(t,20),10),1,0)':eval=frame",
        "-t", &seconds.to_string(), "-ar", "16000", "-ac", "1", audio.to_str().unwrap()]);
    let mut program = Program::start(Some("3G"));
    let answer = program.ask(json!({"do": "recognise", "audio": audio, "language": "zh"}));
    let lines = answer["lines"].as_array().unwrap();
    assert!(lines.len() > 1000, "{} lines", lines.len());
    assert!(lines.last().unwrap()["end"].as_f64().unwrap() > f64::from(seconds) - 20.0);
}
