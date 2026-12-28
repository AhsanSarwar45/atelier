//! Sift's speech program: recognises, speaks, separates and tags sound.
//!
//! atelier-speech --models DIR
//!
//! It reads one JSON request per line and writes one JSON answer per line, in the same order. It
//! ends when its input does, and at once when nobody can read its answers any more. Models are
//! loaded on their first use, and it cannot use the network.
mod audio;
mod models;
mod network;
mod recognise;
mod separation;
mod sound;

use std::fs::File;
use std::io::{BufRead, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::path::PathBuf;
use std::process::ExitCode;

use serde::Deserialize;
use serde_json::{json, Value};

pub type Result<T> = std::result::Result<T, String>;

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
enum Request {
    /// The language and the lines of a recording.
    Recognise { audio: PathBuf, language: Option<String> },
    /// Where somebody speaks.
    Detect { audio: PathBuf },
    /// A text read aloud.
    Speak { text: String, voice: sound::Voice, out: PathBuf, speed: Option<f32> },
    /// The voice and all other sound as two files.
    Separate { audio: PathBuf, voice: PathBuf, rest: PathBuf },
    /// How likely music or effects were added.
    Tag { audio: PathBuf },
}

struct Program {
    folder: models::Folder,
    recogniser: recognise::Recogniser,
    speaker: sound::Speaker,
    splitter: sound::Splitter,
    tagger: sound::Tagger,
}

impl Program {
    fn answer(&mut self, request: Request) -> Result<Value> {
        let folder = &self.folder;
        Ok(match request {
            Request::Recognise { audio, language } => {
                let (language, lines) = self.recogniser.recognise(folder, &audio, language.as_deref())?;
                json!({"language": language, "lines": lines})
            }
            Request::Detect { audio } => json!({"spans": recognise::detect(folder, &audio)?}),
            Request::Speak { text, voice, out, speed } => {
                json!({"seconds": self.speaker.speak(folder, &text, voice, speed.unwrap_or(1.0), &out)?})
            }
            Request::Separate { audio, voice, rest } => {
                self.splitter.separate(folder, &audio, &voice, &rest)?;
                json!({})
            }
            Request::Tag { audio } => json!({"added": self.tagger.added(folder, &audio)?}),
        })
    }
}

fn run(folder: PathBuf) -> std::io::Result<()> {
    network::refuse()?;
    // The models' library may print, so its standard output becomes the error output.
    let mut answers = File::from(std::io::stdout().as_fd().try_clone_to_owned()?);
    // SAFETY: both descriptors are open.
    if unsafe { libc::dup2(libc::STDERR_FILENO, libc::STDOUT_FILENO) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let reader = answers.try_clone()?;
    std::thread::spawn(move || end_without(&reader));
    let mut program = Program {
        folder: models::Folder(folder),
        recogniser: Default::default(),
        speaker: Default::default(),
        splitter: Default::default(),
        tagger: Default::default(),
    };
    for line in std::io::stdin().lock().split(b'\n') {
        let line = line?;
        if line.trim_ascii().is_empty() {
            continue;
        }
        let request = serde_json::from_slice::<Value>(&line);
        let id = request.as_ref().ok().and_then(|request| request.get("id")).cloned().unwrap_or_default();
        let answer = request.and_then(serde_json::from_value).map_err(|error| format!("The request is not valid: {error}"));
        let mut answer = answer.and_then(|request| program.answer(request)).unwrap_or_else(|error| json!({"error": error}));
        answer["id"] = id;
        answers.write_all(format!("{answer}\n").as_bytes())?;
    }
    Ok(())
}

/// Waits until the other end of the answers is closed, because Atelier ended, and ends the program.
/// A long recording would otherwise keep it busy for minutes.
fn end_without(answers: &File) {
    let mut answers = libc::pollfd { fd: answers.as_raw_fd(), events: 0, revents: 0 };
    // SAFETY: `answers` is one valid entry. `_exit` leaves the models' threads alone.
    unsafe {
        while libc::poll(&mut answers, 1, -1) < 1 {}
        libc::_exit(0);
    }
}

fn main() -> ExitCode {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let [flag, folder] = &arguments[..] else {
        eprintln!("usage: atelier-speech --models DIR");
        return ExitCode::from(2);
    };
    if flag != "--models" {
        eprintln!("usage: atelier-speech --models DIR");
        return ExitCode::from(2);
    }
    match run(folder.into()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("atelier-speech: {error}");
            ExitCode::FAILURE
        }
    }
}
